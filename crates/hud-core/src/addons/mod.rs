//! Add-ons: modules from elsewhere, which the user installs from inside the HUD (docs/modules.md).

pub mod source;
mod store;
pub mod unpack;
pub mod web;

use crate::api::{blocking, custom_modules_dir, save_ui, str_of, AppState};
use crate::features::{module_topics, Ask, Feature, Reply, Stop, Topic};
use crate::modules::Topics;
use async_trait::async_trait;
use serde_json::{json, Map, Value};
use source::{GitHub, Repo, Source};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use store::{Newer, Origin, Record, Rights, Store};
use tokio::task::JoinHandle;

const DAY: f64 = 24.0 * 3600.0;
const BROKE: &str = "Something went wrong in the HUD. Try again.";
const LOOK_AGAIN: &str = "This add-on is no longer waiting. Look at it again.";

/// What the user is being asked about.
enum Question {
    Install(Box<Record>),
    /// Websites for a folder placed by hand.
    Allow(String, Rights),
}

#[derive(Default)]
struct State {
    /// The last question, by its ticket.
    waiting: Option<(String, Question)>,
    turns: web::Turns,
    /// The folder that `Store::repair` has seen.
    ready: Option<PathBuf>,
}

#[derive(Clone, Default)]
pub struct Addons {
    hub: GitHub,
    state: Arc<Mutex<State>>,
}

/// Text from an add-on for one line of the HUD's own words: it cannot turn them around or end a quotation.
fn line(text: &str, most: usize) -> String {
    let turns = |c: char| matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
    let clean = text.chars().map(|c| match c {
        '"' | '“' | '”' | '„' | '«' | '»' => '\'',
        c if c.is_whitespace() => ' ',
        c => c,
    });
    clean.filter(|c| !c.is_control() && !turns(*c)).take(most).collect::<String>().trim().to_string()
}

/// Reads and checks the manifest of the add-on in `folder`, which this HUD would run as `id`.
fn manifest(folder: &Path, core: &AppState) -> Result<(String, Value), String> {
    const UNREADABLE: &str = "Its module.json cannot be read.";
    let m = crate::modules::read_manifest(folder).ok_or(UNREADABLE)?;
    let id = m["id"].as_str().filter(|id| crate::modules::valid_id(id)).ok_or("Its module.json has no usable id.")?.to_string();
    if id == "custom" || core.ui_dir.join("modules").join(&id).exists() {
        return Err(format!("The HUD already has a module “{id}” of its own."));
    }
    with_topics(core, |topics| crate::modules::check_addon(&m, &id, topics)).map_err(|why| match why {
        crate::modules::NEWER => "It needs a newer HUD.".to_string(),
        why => format!("Its module.json cannot be used: {why}."),
    })?;
    let entry = m["entry"].as_str().unwrap_or_default();
    if !folder.join(entry).is_file() {
        return Err(format!("Its page {entry} is missing."));
    }
    Ok((id, m))
}

fn with_topics<T>(core: &AppState, f: impl FnOnce(&Topics) -> T) -> T {
    let topics = module_topics(&core.features);
    let module: Vec<&str> = topics.iter().map(|t| t.name).collect();
    let web: Vec<&str> = topics.iter().filter(|t| t.for_web.is_some()).map(|t| t.name).collect();
    f(&Topics { module: &module, web: &web })
}

/// The modules as the page gets them: an add-on with what the user approved, and no more.
fn modules(store: &Store, core: &AppState) -> Vec<Value> {
    let mut list = with_topics(core, |topics| crate::modules::list(&core.ui_dir, &store.dir, topics, &core.paths.ui_log));
    let book = store.book();
    for m in list.iter_mut().filter(|m| m["source"] == "custom") {
        let id = str_of(m.get("id"));
        let wanted = Rights { data: Rights::wanted(m).data, hosts: strings(&m["blocked"]) };
        let installed = store.installed(&book, &id);
        let approved = installed.as_ref().map(|(_, r)| r.rights.clone()).or_else(|| book.hand.get(&id).cloned()).unwrap_or_default();
        if let Some((ticket, _)) = &installed {
            m["data"] = wanted.data.iter().filter(|t| approved.data.contains(t)).cloned().collect();
            if approved.web() {
                m["form"] = json!("web"); // also when its file no longer names a website
            }
            m["rev"] = json!(ticket.get(..8));
        }
        // It may send what it sees, so the websites count only with the data they were approved with.
        let as_approved = wanted.data.iter().all(|t| approved.data.contains(t));
        let (hosts, blocked): (Vec<_>, Vec<_>) = wanted.hosts.into_iter().partition(|h| as_approved && approved.hosts.contains(h));
        m["hosts"] = json!(hosts);
        m["blocked"] = json!(blocked);
    }
    list
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect()
}

/// What `GET /api/addons` answers.
fn addons(store: &Store, core: &AppState) -> Value {
    let (book, modules) = (store.book(), modules(store, core));
    let installed = store.all_installed(&book);
    let entry = |id: &str| modules.iter().find(|m| m["source"] == "custom" && m["id"] == *id);
    let mut list: Vec<Value> = Vec::new();
    for (_, r) in &installed {
        let part = |k: &str| entry(&r.id).map_or_else(|| json!([]), |m| m[k].clone());
        let follows = if let Origin::GitHub { follows, .. } = &r.from { follows.clone() } else { None };
        list.push(json!({
            "id": r.id, "name": r.name, "version": r.version, "kind": r.from.kind(), "from": r.from.text(), "follows": follows,
            "hosts": part("hosts"), "blocked": part("blocked"),
            "update": r.update.as_ref().map(|u| &u.version), "undo": store.previous(&book, &r.id).map(|p| p.version),
        }));
    }
    for m in modules.iter().filter(|m| m["source"] == "custom" && !installed.iter().any(|(_, r)| m["id"] == *r.id)) {
        list.push(json!({
            "id": m["id"], "name": line(&str_of(m.get("name")), 60), "version": m["version"].as_str().map(|v| line(v, 20)), "kind": "hand", "from": null,
            "follows": null, "hosts": m["hosts"], "blocked": m["blocked"], "update": null, "undo": null,
        }));
    }
    list.sort_by_key(|a| a["name"].as_str().unwrap_or_default().to_lowercase());
    json!({"addons": list, "removed": store.removed(&book).map(|r| json!({"id": r.id, "name": r.name}))})
}

/// Whether tiles of this kind have anything of the user's: text in a note, a key in an option.
fn has_saved(core: &AppState, id: &str) -> bool {
    let cfg = core.cfg();
    let (layout, waiting) = cfg.ui.full_layout();
    let filled = |v: &Value| v.as_object().is_some_and(|o| !o.is_empty());
    let has = |t: &Value| t["type"] == *id && (filled(&t["data"]) || filled(&t["opts"]));
    layout.is_some_and(|l| crate::modules::tiles(&l).any(has)) || waiting.iter().any(|k| has(&k["tile"]))
}

/// The question to the user. `old`: what is in use now, and may do.
fn ask(core: &AppState, ticket: &str, id: &str, m: &Value, wanted: &Rights, old: Option<&Rights>) -> Value {
    let none = Rights::default();
    let old = old.unwrap_or(&none);
    let topics = module_topics(&core.features);
    let sees = wanted.data.iter().map(|name| {
        let form = topics.iter().find(|t| t.name == name).and_then(|t| if wanted.web() { t.for_web.as_ref() } else { t.for_modules.as_ref() });
        json!({"topic": name, "about": form.map_or(name.as_str(), |f| f.about), "new": wanted.new_topic(name, old)})
    });
    json!({
        "ok": true, "ticket": ticket, "id": id, "name": line(&str_of(m.get("name")), 60), "version": version(m), "replaces": null,
        "description": line(m["description"].as_str().unwrap_or_default(), 300), "saved": has_saved(core, id),
        "sees": sees.collect::<Vec<_>>(),
        "hosts": wanted.hosts.iter().map(|h| json!({"name": h, "new": !old.hosts.contains(h)})).collect::<Vec<_>>(),
    })
}

fn version(m: &Value) -> Option<String> {
    m["version"].as_str().map(|v| line(v, 20)).filter(|v| !v.is_empty())
}

/// What to call a state without a version of its own.
fn or_commit(version: Option<String>, commit: &str) -> String {
    version.unwrap_or_else(|| commit.get(..7).unwrap_or("(no version)").to_string())
}

fn show_tiles(core: &AppState, id: &str, show: bool) {
    let _ = save_ui(core, |cfg| {
        cfg.ui.hidden_addons.retain(|a| a != id);
        if !show {
            cfg.ui.hidden_addons.push(id.to_string());
        }
        Ok(())
    }); // logged there; without it the tile says that its module is missing
}

type Done = Result<Value, String>;

impl Addons {
    pub fn with(hub: GitHub) -> Addons {
        Addons { hub, ..Default::default() }
    }

    /// Works on the store, one caller at a time.
    async fn on_disk<T: Send + 'static>(&self, core: &Arc<AppState>, f: impl FnOnce(&mut State, &Store, &AppState) -> Result<T, String> + Send + 'static) -> Result<T, String> {
        let (state, core) = (self.state.clone(), core.clone());
        let done = blocking(move || {
            let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
            let store = Store::new(custom_modules_dir(&core), core.paths.data.join("addons.json"));
            if state.ready.as_ref() != Some(&store.dir) {
                store.repair();
                state.ready = Some(store.dir.clone());
            }
            f(&mut state, &store, &core)
        });
        done.await.unwrap_or_else(|| Err(BROKE.into()))
    }

    /// Copies an add-on into the waiting folder and prepares the question about it. `update`: the id it must have; then it
    /// goes in at once when it asks for nothing new.
    async fn fetch(&self, core: &Arc<AppState>, source: Source, update: Option<String>, found: Option<source::Found>) -> Done {
        let (bytes, inside, from) = match source {
            Source::GitHub(repo, at) => {
                let found = match found {
                    Some(f) => f,
                    None => self.hub.find(&repo, &at).await?,
                };
                let bytes = self.hub.download(&repo, &found.commit).await?;
                (Some(bytes), found.folder.clone(), Origin::GitHub { owner: repo.owner, name: repo.name, folder: found.folder, commit: found.commit, follows: found.follows })
            }
            Source::Zip(path) => (None, String::new(), Origin::Zip { path: path.display().to_string() }),
            Source::Folder(path) => (None, String::new(), Origin::Folder { path: path.display().to_string() }),
        };
        let ticket = uuid::Uuid::new_v4().simple().to_string();
        let store = self.on_disk(core, |_, store, _| Ok(store.clone())).await?;
        let (at, mine) = (store.waiting(&ticket), ticket.clone());
        let copied = blocking(move || {
            match (&from, bytes) {
                (Origin::Folder { path }, _) => unpack::folder(Path::new(path), &at)?,
                (Origin::Zip { path }, _) => unpack::zip(&read_zip(path)?, "", &at)?,
                (_, bytes) => unpack::zip(&bytes.unwrap_or_default(), &inside, &at)?,
            }
            store.sign(&mine)?;
            Ok::<_, String>(from)
        });
        let from = copied.await.unwrap_or_else(|| Err(BROKE.into()))?;
        self.on_disk(core, move |state, store, core| {
            let done = prepare(state, store, core, &ticket, from, update);
            if done.is_err() || state.waiting.as_ref().is_none_or(|(t, _)| *t != ticket) {
                let _ = std::fs::remove_dir_all(store.waiting(&ticket));
            }
            done
        })
        .await
    }

    async fn update(&self, core: &Arc<AppState>, id: String) -> Done {
        const NEWEST: &str = "This is the newest version.";
        let mine = id.clone();
        let record = self.on_disk(core, move |_, store, _| store.mine(&store.book(), &mine).map(|(_, r)| r)).await?;
        let Origin::GitHub { owner, name, folder, commit, follows: Some(follows) } = record.from else {
            return Err("There is nowhere to look for a newer version of it.".into());
        };
        let repo = Repo { owner, name };
        let found = self.hub.newest(&repo, &folder, &follows).await?.filter(|f| f.commit != commit).ok_or(NEWEST)?;
        self.fetch(core, Source::GitHub(repo, source::At::Newest), Some(id), Some(found)).await
    }

    /// Asks GitHub about every add-on that has a place to look for updates.
    async fn check(&self, core: &Arc<AppState>) -> Done {
        let now = (core.clock)();
        let list = self.on_disk(core, move |_, store, _| {
            let mut book = store.book();
            book.checked = now;
            store.save(&book)?;
            Ok(store.all_installed(&book))
        });
        let mut failed = None;
        for (ticket, r) in list.await? {
            let update = match self.newer(r).await {
                Ok(Some(update)) => update,
                Ok(None) => continue,
                // the others can still be asked about
                Err(e) => {
                    failed.get_or_insert(e);
                    continue;
                }
            };
            self.on_disk(core, move |_, store, _| {
                let mut book = store.book();
                if let Some(r) = book.records.get_mut(&ticket) {
                    r.update = update;
                }
                store.save(&book)
            })
            .await?;
        }
        failed.map_or(Ok(json!({})), Err)
    }

    /// The update there is for an add-on, if any; `None` when it has no place to look.
    async fn newer(&self, r: Record) -> Result<Option<Option<Newer>>, String> {
        let Origin::GitHub { owner, name, folder, commit, follows: Some(follows) } = r.from else { return Ok(None) };
        let repo = Repo { owner, name };
        let Some(f) = self.hub.newest(&repo, &folder, &follows).await?.filter(|f| f.commit != commit) else { return Ok(Some(None)) };
        let version = self.hub.version(&repo, &f).await?.map(|v| line(&v, 20)).filter(|v| !v.is_empty() && *v != r.version);
        Ok(Some(Some(Newer { version: or_commit(version, &f.commit), commit: f.commit })))
    }

    /// Whether the last look for updates is a day ago, and the user has not turned it off.
    async fn due(&self, core: &Arc<AppState>) -> bool {
        let off = core.cfg().extra.get("modules").is_some_and(|m| m["check_updates"] == false);
        let now = (core.clock)();
        !off && self.on_disk(core, move |_, store, _| Ok((now - store.book().checked).abs() >= DAY)).await.unwrap_or(false)
    }

    async fn read_web(&self, core: &Arc<AppState>, addon: String, tile: String, url: String) -> Done {
        let now = (core.clock)();
        let hosts = self.on_disk(core, move |state, store, core| {
            if !state.turns.take(&format!("{addon}/{tile}"), now) {
                return Err("too many requests".into());
            }
            let m = modules(store, core).into_iter().find(|m| m["source"] == "custom" && m["id"] == addon);
            Ok(m.map(|m| strings(&m["hosts"])).unwrap_or_default())
        });
        let answer = web::fetch(&url, &hosts.await?).await?;
        Ok(match answer.body {
            web::Body::Json(v) => json!({"status": answer.status, "json": v}),
            web::Body::Text(t) => json!({"status": answer.status, "text": t}),
        })
    }
}

fn read_zip(path: &str) -> Result<Vec<u8>, String> {
    let failed = |e: std::io::Error| format!("The zip file cannot be read: {e}");
    if std::fs::metadata(path).map_err(failed)?.len() > source::MAX_ZIP as u64 {
        return Err("The zip file is larger than 25 MB.".into());
    }
    std::fs::read(path).map_err(failed)
}

/// Checks what was copied, and asks the user or, for an update that wants nothing new, installs it.
fn prepare(state: &mut State, store: &Store, core: &AppState, ticket: &str, from: Origin, update: Option<String>) -> Done {
    let (id, m) = manifest(&store.waiting(ticket), core)?;
    if let Some(old) = update.as_ref().filter(|old| **old != id) {
        return Err(format!("The new version calls itself “{id}” and no longer “{old}”, so it is another add-on."));
    }
    let book = store.book();
    store.free(&book, &id, &from)?;
    let old = store.installed(&book, &id).map(|(_, r)| r);
    let wanted = Rights::wanted(&m);
    let commit = if let Origin::GitHub { commit, .. } = &from { commit.as_str() } else { "" };
    let version = or_commit(version(&m), commit);
    let record = Record { id: id.clone(), name: line(&str_of(m.get("name")), 60), version: version.clone(), from, rights: wanted.clone(), update: None };
    if update.is_some() && old.as_ref().is_some_and(|o| wanted.within(&o.rights)) {
        store.install(ticket, record)?;
        return Ok(json!({"installed": id}));
    }
    let mut look = ask(core, ticket, &id, &m, &wanted, old.as_ref().map(|o| &o.rights));
    look["version"] = json!(version);
    look["from"] = json!(record.from.text());
    look["replaces"] = json!(old.map(|o| o.version));
    put_away(state, store);
    state.waiting = Some((ticket.to_string(), Question::Install(Box::new(record))));
    Ok(look)
}

/// Forgets the last question.
fn put_away(state: &mut State, store: &Store) {
    if let Some((ticket, _)) = state.waiting.take() {
        let _ = std::fs::remove_dir_all(store.waiting(&ticket));
    }
}

/// Asks about the websites that a folder placed by hand names.
fn allow(state: &mut State, store: &Store, core: &AppState, id: &str) -> Done {
    let book = store.book();
    let list = modules(store, core);
    let m = list.iter().find(|m| m["source"] == "custom" && m["id"] == *id).ok_or("That add-on is not here.")?;
    let blocked = strings(&m["blocked"]);
    if blocked.is_empty() || store.installed(&book, id).is_some() {
        return Err("There is no website to allow.".into());
    }
    let wanted = Rights { data: Rights::wanted(m).data, hosts: strings(&m["hosts"]).into_iter().chain(blocked).collect() };
    let ticket = uuid::Uuid::new_v4().simple().to_string();
    let mut look = ask(core, &ticket, id, m, &wanted, book.hand.get(id));
    look["allow"] = json!(true);
    look["from"] = Value::Null;
    put_away(state, store);
    state.waiting = Some((ticket, Question::Allow(id.to_string(), wanted)));
    Ok(look)
}

/// The user said yes.
fn install(state: &mut State, store: &Store, core: &AppState, ticket: &str) -> Done {
    let (ticket, question) = state.waiting.take_if(|(t, _)| t == ticket).ok_or(LOOK_AGAIN)?;
    let id = match question {
        Question::Install(record) => {
            let id = record.id.clone();
            if let Err(why) = store.install(&ticket, *record) {
                let _ = std::fs::remove_dir_all(store.waiting(&ticket));
                return Err(why);
            }
            show_tiles(core, &id, true);
            id
        }
        Question::Allow(id, rights) => {
            let mut book = store.book();
            book.hand.insert(id.clone(), rights);
            store.save(&book)?;
            id
        }
    };
    Ok(json!({"id": id}))
}

#[async_trait]
impl Feature for Addons {
    fn topics(&self) -> &'static [Topic] {
        const { &[Topic::new("addons", "addons", Duration::from_secs(60)), Topic::new("modules", "modules", Duration::from_secs(60))] }
    }

    async fn read(&self, topic: &str, _ask: &Ask<'_>, core: &Arc<AppState>) -> Reply {
        let done = if topic == "addons" {
            self.on_disk(core, |_, store, core| Ok(addons(store, core))).await
        } else {
            let topics: Vec<Value> = module_topics(&core.features).iter().map(|t| json!({"name": t.name, "path": t.path, "every": t.every.as_millis()})).collect();
            self.on_disk(core, |_, store, core| Ok(modules(store, core))).await.map(|m| json!({"modules": m, "topics": topics}))
        };
        Reply::found(done.ok())
    }

    fn actions(&self) -> &'static [&'static str] {
        &[
            "addons/look", "addons/update", "addons/allow", "addons/install", "addons/cancel", "addons/undo", "addons/remove",
            "addons/restore", "addons/check", "addons/fetch",
        ]
    }

    async fn act(&self, action: &str, body: &Map<String, Value>, core: &Arc<AppState>) -> Reply {
        let text = |k: &str| str_of(body.get(k));
        let (id, ticket) = (text("id"), text("ticket"));
        let done = match action {
            "addons/look" => {
                let typed = text("from");
                match blocking(move || source::parse(&typed)).await.unwrap_or_else(|| Err(BROKE.into())) {
                    Ok(source) => self.fetch(core, source, None, None).await,
                    Err(why) => Err(why),
                }
            }
            "addons/update" => self.update(core, id).await,
            "addons/check" => self.check(core).await,
            "addons/fetch" => self.read_web(core, text("addon"), text("tile"), text("url")).await,
            "addons/allow" => self.on_disk(core, move |state, store, core| allow(state, store, core, &id)).await,
            "addons/install" => self.on_disk(core, move |state, store, core| install(state, store, core, &ticket)).await,
            "addons/cancel" => {
                self.on_disk(core, move |state, store, _| {
                    if state.waiting.as_ref().is_some_and(|(t, _)| *t == ticket) {
                        put_away(state, store);
                    }
                    Ok(json!({}))
                })
                .await
            }
            "addons/undo" => self.on_disk(core, move |_, store, _| store.undo(&id).map(|()| json!({"id": id}))).await,
            "addons/remove" => {
                self.on_disk(core, move |_, store, core| {
                    store.remove(&id)?;
                    show_tiles(core, &id, false);
                    Ok(json!({}))
                })
                .await
            }
            "addons/restore" => {
                self.on_disk(core, |_, store, core| {
                    let id = store.restore()?;
                    show_tiles(core, &id, true);
                    Ok(json!({"id": id}))
                })
                .await
            }
            _ => return Reply::not_found(),
        };
        match done {
            Ok(mut v) => {
                v["ok"] = json!(true);
                Reply::json(200, v)
            }
            Err(why) => Reply::json(400, json!({"ok": false, "error": why})),
        }
    }

    /// Looks for updates once a day.
    fn start(&self, core: &Arc<AppState>, stop: &Stop) -> Vec<JoinHandle<()>> {
        let (me, core, stop) = (self.clone(), core.clone(), stop.clone());
        vec![tokio::spawn(async move {
            let mut wait = Duration::from_secs(60);
            loop {
                tokio::select! {
                    _ = crate::runtime::stopped(stop.clone()) => break,
                    _ = tokio::time::sleep(wait) => {}
                }
                wait = Duration::from_secs(3600);
                if me.due(&core).await {
                    if let Err(why) = me.check(&core).await {
                        crate::logs::append_capped(&core.paths.ui_log, &format!("add-ons: no look for updates: {why}"));
                    }
                }
            }
        })]
    }
}

#[cfg(test)]
mod testing {
    use std::net::SocketAddr;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A website on this machine: `answer` gets the path and gives status line, headers and body. Returns its address
    /// and every request it was sent.
    pub async fn site(answer: impl Fn(&str) -> Vec<u8> + Send + Sync + 'static) -> (SocketAddr, Arc<Mutex<Vec<String>>>) {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (at, seen) = (l.local_addr().unwrap(), Arc::new(Mutex::new(Vec::new())));
        let answer = Arc::new(answer);
        let log = seen.clone();
        tokio::spawn(async move {
            while let Ok((mut c, _)) = l.accept().await {
                let (log, answer) = (log.clone(), answer.clone());
                tokio::spawn(async move {
                    let mut buf = vec![0; 4096];
                    let n = c.read(&mut buf).await.unwrap_or(0);
                    let asked = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let path = asked.split(' ').nth(1).unwrap_or_default().to_string();
                    log.lock().unwrap().push(asked);
                    let _ = c.write_all(&answer(&path)).await;
                });
            }
        });
        (at, seen)
    }
}
