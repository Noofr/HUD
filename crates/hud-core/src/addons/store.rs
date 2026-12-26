//! The add-ons on disk, and what the user approved for each.
//!
//! Every installed folder holds a random ticket, and its approvals are kept elsewhere under that ticket. So they belong
//! to exactly the files that were shown, wherever a folder is moved and wherever the HUD is stopped.

use super::source::Repo;
use crate::platform::move_folder;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::{fs, io};

/// The file in an installed folder that holds its ticket. No add-on can bring one: files with a dot stay out.
const TICKET: &str = ".addon";
const WAITING: &str = ".waiting";
const PREVIOUS: &str = ".previous";
const REMOVED: &str = ".removed";

/// What an add-on asks for, or may have.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Rights {
    pub data: Vec<String>,
    pub hosts: Vec<String>,
}

impl Rights {
    /// Those a manifest asks for.
    pub fn wanted(m: &Value) -> Rights {
        let data = m["data"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
        Rights { data, hosts: crate::modules::hosts(m).into_iter().map(String::from).collect() }
    }

    /// Whether it gets the short form of the data.
    pub fn web(&self) -> bool {
        !self.hosts.is_empty()
    }

    /// Whether this topic would show more than `old` allows. The long form of a topic is more than the short one.
    pub fn new_topic(&self, topic: &String, old: &Rights) -> bool {
        !old.data.contains(topic) || (old.web() && !self.web())
    }

    pub fn within(&self, old: &Rights) -> bool {
        !self.data.iter().any(|t| self.new_topic(t, old)) && self.hosts.iter().all(|h| old.hosts.contains(h))
    }
}

/// Where an add-on came from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Origin {
    GitHub {
        owner: String,
        name: String,
        folder: String,
        commit: String,
        follows: Option<String>,
    },
    Zip {
        path: String,
    },
    Folder {
        path: String,
    },
}

impl Origin {
    pub fn kind(&self) -> &'static str {
        match self {
            Origin::GitHub { .. } => "github",
            Origin::Zip { .. } => "zip",
            Origin::Folder { .. } => "folder",
        }
    }

    pub fn text(&self) -> String {
        match self {
            Origin::GitHub { owner, name, folder, .. } => Repo { owner: owner.clone(), name: name.clone() }.link(folder),
            Origin::Zip { path } | Origin::Folder { path } => path.clone(),
        }
    }

    /// Whether `other` may take its place: the same folder of the same repository, or both from this machine.
    fn same(&self, other: &Origin) -> bool {
        match (self, other) {
            (Origin::GitHub { owner: a, name: b, folder: c, .. }, Origin::GitHub { owner: x, name: y, folder: z, .. }) => {
                a.eq_ignore_ascii_case(x) && b.eq_ignore_ascii_case(y) && c == z
            }
            (Origin::GitHub { .. }, _) | (_, Origin::GitHub { .. }) => false,
            _ => true,
        }
    }
}

/// A newer state on GitHub.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Newer {
    pub commit: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    pub name: String,
    /// As it calls itself, else the start of the commit.
    pub version: String,
    pub from: Origin,
    pub rights: Rights,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<Newer>,
}

/// `addons.json`.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Book {
    /// By ticket.
    pub records: BTreeMap<String, Record>,
    /// Websites the user allowed to a folder placed by hand, by its name.
    pub hand: BTreeMap<String, Rights>,
    /// When GitHub was last asked for updates.
    pub checked: f64,
}

#[derive(Clone)]
pub struct Store {
    pub dir: PathBuf,
    file: PathBuf,
}

/// A folder that is out of the way, or was never there.
struct Aside {
    from: PathBuf,
    to: PathBuf,
}

impl Aside {
    fn put_back(self) {
        let _ = move_folder(&self.to, &self.from);
    }

    fn gone(self) {
        let _ = delete(&self.to);
    }
}

fn why(what: &str) -> impl Fn(io::Error) -> String + '_ {
    move |e| format!("{what}: {e}")
}

fn delete(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

/// The names in one of the store's own folders.
fn names(dir: &Path) -> Vec<String> {
    fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()).collect()
}

impl Store {
    pub fn new(dir: PathBuf, file: PathBuf) -> Store {
        Store { dir, file }
    }

    /// Unreadable means that nothing is approved, so an add-on can lose rights this way but never gain any.
    pub fn book(&self) -> Book {
        fs::read(&self.file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, book: &Book) -> Result<(), String> {
        let text = serde_json::to_vec_pretty(book).map_err(|e| e.to_string())?;
        crate::private_file::write(&self.file, &text).map_err(why("The list of add-ons could not be saved"))
    }

    fn place(&self, own: &str, id: &str) -> PathBuf {
        self.dir.join(own).join(id)
    }

    /// The folder that a new add-on is copied to before anybody sees it.
    pub fn waiting(&self, ticket: &str) -> PathBuf {
        self.place(WAITING, ticket)
    }

    pub fn sign(&self, ticket: &str) -> Result<(), String> {
        fs::write(self.waiting(ticket).join(TICKET), ticket).map_err(why("The add-on could not be copied"))
    }

    /// The ticket and record of an installed folder. One placed by hand has none, whatever it says of itself.
    fn record(&self, book: &Book, folder: &Path) -> Option<(String, Record)> {
        // a link leads to a folder of the user's own
        fs::symlink_metadata(folder).ok().filter(|m| m.is_dir())?;
        let ticket = fs::read_to_string(folder.join(TICKET)).ok()?;
        let record = book.records.get(&ticket).filter(|r| folder.file_name().is_some_and(|f| f == r.id.as_str()))?;
        Some((ticket, record.clone()))
    }

    pub fn installed(&self, book: &Book, id: &str) -> Option<(String, Record)> {
        self.record(book, &self.dir.join(id))
    }

    pub fn previous(&self, book: &Book, id: &str) -> Option<Record> {
        self.record(book, &self.place(PREVIOUS, id)).map(|(_, r)| r)
    }

    pub fn removed(&self, book: &Book) -> Option<Record> {
        names(&self.dir.join(REMOVED)).iter().find_map(|id| self.record(book, &self.place(REMOVED, id))).map(|(_, r)| r)
    }

    /// Every installed add-on, also one whose manifest this HUD cannot use.
    pub fn all_installed(&self, book: &Book) -> Vec<(String, Record)> {
        let mut ids = names(&self.dir);
        ids.sort();
        ids.iter().filter(|id| crate::modules::valid_id(id)).filter_map(|id| self.installed(book, id)).collect()
    }

    /// The HUD may have been stopped between two moves: what is only in `.previous` was in use.
    pub fn repair(&self) {
        let _ = delete(&self.dir.join(WAITING));
        for id in names(&self.dir.join(PREVIOUS)) {
            if fs::symlink_metadata(self.dir.join(&id)).is_err() {
                let _ = move_folder(&self.place(PREVIOUS, &id), &self.dir.join(&id));
            }
        }
    }

    /// Why an add-on from `from` may not be installed as `id`.
    pub fn free(&self, book: &Book, id: &str, from: &Origin) -> Result<(), String> {
        match self.installed(book, id) {
            Some((_, r)) if r.from.same(from) => Ok(()),
            Some((_, r)) => Err(format!("“{id}” is already installed from {}. Remove that one first.", r.from.text())),
            None if fs::symlink_metadata(self.dir.join(id)).is_ok() => {
                Err(format!("There is already a folder “{id}” that was placed by hand. Move it away first."))
            }
            None => Ok(()),
        }
    }

    /// Takes a folder out of the way until the work is done, so that it is still there when that fails.
    fn aside(&self, folder: &Path) -> io::Result<Aside> {
        let to = self.waiting(&uuid::Uuid::new_v4().simple().to_string());
        if fs::symlink_metadata(folder).is_ok() {
            fs::create_dir_all(self.dir.join(WAITING))?;
            move_folder(folder, &to)?;
        }
        Ok(Aside { from: folder.to_path_buf(), to })
    }

    /// Puts the waiting folder in use. The one it replaces becomes the version before.
    pub fn install(&self, ticket: &str, record: Record) -> Result<(), String> {
        const NOT_DONE: &str = "It could not be installed";
        let mut book = self.book();
        self.free(&book, &record.id, &record.from)?;
        let (id, now) = (record.id.clone(), self.dir.join(&record.id));
        // Written first: a folder that is in use without its record would count as placed by hand.
        book.records.insert(ticket.to_string(), record);
        self.save(&book)?;
        let before = self.place(PREVIOUS, &id);
        let oldest = self.aside(&before).map_err(why(NOT_DONE))?;
        let replaces = now.exists();
        let moved = || {
            if replaces {
                fs::create_dir_all(self.dir.join(PREVIOUS))?;
                move_folder(&now, &before)?;
            }
            move_folder(&self.waiting(ticket), &now).inspect_err(|_| {
                if replaces {
                    let _ = move_folder(&before, &now);
                }
            })
        };
        if let Err(e) = moved() {
            oldest.put_back();
            return Err(why(NOT_DONE)(e));
        }
        oldest.gone();
        let _ = delete(&self.dir.join(REMOVED));
        self.tidy(book);
        Ok(())
    }

    /// The installed add-on `id`, or why there is none.
    pub fn mine(&self, book: &Book, id: &str) -> Result<(String, Record), String> {
        let there = crate::modules::valid_id(id) && fs::symlink_metadata(self.dir.join(id)).is_ok();
        self.installed(book, id).filter(|_| there).ok_or_else(|| match there {
            true => format!("The folder “{id}” was placed by hand, so the HUD leaves it alone."),
            false => "That add-on is not installed.".to_string(),
        })
    }

    pub fn undo(&self, id: &str) -> Result<(), String> {
        const NOT_DONE: &str = "It could not be put back";
        let book = self.book();
        let (ticket, _) = self.mine(&book, id)?;
        self.previous(&book, id).ok_or("The version before is no longer here.")?;
        let (now, before, away) = (self.dir.join(id), self.place(PREVIOUS, id), self.waiting(&ticket));
        fs::create_dir_all(self.dir.join(WAITING)).and_then(|()| move_folder(&now, &away)).map_err(why(NOT_DONE))?;
        if let Err(e) = move_folder(&before, &now) {
            let _ = move_folder(&away, &now);
            return Err(why(NOT_DONE)(e));
        }
        let _ = delete(&away);
        self.tidy(book);
        Ok(())
    }

    /// Takes it out of use. `restore` brings it back until something else is installed or removed.
    pub fn remove(&self, id: &str) -> Result<(), String> {
        const NOT_DONE: &str = "It could not be removed";
        let book = self.book();
        self.mine(&book, id)?;
        // first, or `repair` would bring it back into use
        let before = self.aside(&self.place(PREVIOUS, id)).map_err(why(NOT_DONE))?;
        let to = self.place(REMOVED, id);
        let moved = delete(&to).and_then(|()| fs::create_dir_all(self.dir.join(REMOVED))).and_then(|()| move_folder(&self.dir.join(id), &to));
        if let Err(e) = moved {
            before.put_back();
            return Err(why(NOT_DONE)(e));
        }
        before.gone();
        for other in names(&self.dir.join(REMOVED)).iter().filter(|o| *o != id) {
            let _ = delete(&self.place(REMOVED, other)); // only the last one can be brought back
        }
        self.tidy(book);
        Ok(())
    }

    pub fn restore(&self) -> Result<String, String> {
        let book = self.book();
        let r = self.removed(&book).ok_or("There is nothing to bring back.")?;
        self.free(&book, &r.id, &r.from)?;
        move_folder(&self.place(REMOVED, &r.id), &self.dir.join(&r.id)).map_err(why("It could not be brought back"))?;
        Ok(r.id)
    }

    /// Forgets the records of folders that are gone. They do no harm, so it does not matter when this fails.
    fn tidy(&self, mut book: Book) {
        let mut left = self.all_installed(&book);
        for own in [PREVIOUS, REMOVED] {
            left.extend(names(&self.dir.join(own)).iter().filter_map(|id| self.record(&book, &self.place(own, id))));
        }
        book.records.retain(|ticket, _| left.iter().any(|(t, _)| t == ticket));
        book.hand.retain(|id, _| self.dir.join(id).exists() && !left.iter().any(|(_, r)| r.id == *id));
        let _ = self.save(&book);
    }
}
