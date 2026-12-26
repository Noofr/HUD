//! Where an add-on comes from: what the user typed, and what GitHub says about it.

use super::unpack::plain_name;
use reqwest::{redirect, Url};
use serde_json::Value;
use std::path::PathBuf;
use std::time::Duration;

/// The whole repository comes along, even when the add-on is one folder of it.
pub(super) const MAX_ZIP: usize = 25 * 1024 * 1024;
const NO_ANSWER: &str = "GitHub did not answer. Try again later.";

#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    GitHub(Repo, At),
    Zip(PathBuf),
    Folder(PathBuf),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Repo {
    pub owner: String,
    pub name: String,
}

/// Which state of a repository a link means.
#[derive(Debug, Clone, PartialEq)]
pub enum At {
    /// The newest release, or the main branch where there is none.
    Newest,
    Tag(String),
    /// What follows `/tree/`: a branch, tag or commit and then a folder. Only GitHub knows where the name of a branch ends.
    Tree(Vec<String>),
}

/// An exact state of an add-on on GitHub.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub commit: String,
    /// The add-on's folder in the repository; empty for the outermost.
    pub folder: String,
    /// What it is updated from: `releases`, `branch <name>`, or nothing for a tag or commit.
    pub follows: Option<String>,
    /// The name of the release.
    pub release: Option<String>,
}

const HOW: &str = "Give a GitHub link, or the full path of a folder or zip file.";

/// A path as Windows' "Copy as path" and the Mac's Finder give it, or a link as the browser shows it.
pub fn parse(typed: &str) -> Result<Source, String> {
    let t = typed.trim();
    let t = t.strip_prefix(['"', '\'']).and_then(|t| t.strip_suffix(['"', '\''])).unwrap_or(t);
    let link = t.strip_prefix("https://").or_else(|| t.strip_prefix("http://")).unwrap_or(t);
    let link = link.strip_prefix("www.").unwrap_or(link);
    if let Some(rest) = link.strip_prefix("github.com/").or_else(|| t.strip_prefix("git@github.com:")) {
        return github(rest);
    }
    if t.contains("://") {
        return Err(format!("Only links to github.com can be added. {HOW}"));
    }
    let path = match t.strip_prefix("~/") {
        Some(rest) => crate::machine::real_home().join(rest),
        None => PathBuf::from(t),
    };
    if !path.is_absolute() {
        return Err(HOW.into());
    }
    match std::fs::metadata(&path) {
        Ok(m) if m.is_dir() => Ok(Source::Folder(path)),
        Ok(_) if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) => Ok(Source::Zip(path)),
        Ok(_) => Err(format!("That file is not a zip file. {HOW}")),
        Err(_) => Err(format!("There is nothing at {t}.")),
    }
}

fn github(rest: &str) -> Result<Source, String> {
    const NOT_ONE: &str = "That link does not lead to a repository, branch, tag or folder on GitHub.";
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let decode = |s: &str| percent_encoding::percent_decode_str(s).decode_utf8().ok().map(|s| s.into_owned()).filter(|s| plain_name(s));
    let parts: Option<Vec<String>> = rest.split('/').filter(|s| !s.is_empty()).map(decode).collect();
    let parts = parts.ok_or(NOT_ONE)?;
    let [owner, name, more @ ..] = parts.as_slice() else { return Err(NOT_ONE.into()) };
    let name = name.strip_suffix(".git").unwrap_or(name);
    let plain = |s: &str, also: &str| (1..=100).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || also.as_bytes().contains(&b));
    if !plain(owner, "-") || !plain(name, "-_.") || name.starts_with("..") {
        return Err(NOT_ONE.into());
    }
    let more: Vec<&str> = more.iter().map(String::as_str).collect();
    let at = match more.as_slice() {
        [] | ["releases"] | ["releases", "latest"] => At::Newest,
        ["releases", "tag", tag @ ..] if !tag.is_empty() => At::Tag(tag.join("/")),
        ["tree", rest @ ..] if !rest.is_empty() => At::Tree(rest.iter().map(|s| s.to_string()).collect()),
        _ => return Err(NOT_ONE.into()),
    };
    Ok(Source::GitHub(Repo { owner: owner.clone(), name: name.into() }, at))
}

impl Repo {
    pub fn link(&self, folder: &str) -> String {
        let end = if folder.is_empty() { String::new() } else { format!("/{folder}") };
        format!("github.com/{}/{}{end}", self.owner, self.name)
    }
}

/// GitHub's two servers; the tests put one of their own in their place.
#[derive(Clone)]
pub struct GitHub {
    pub api: String,
    pub files: String,
}

impl Default for GitHub {
    fn default() -> Self {
        GitHub { api: "https://api.github.com".into(), files: "https://codeload.github.com".into() }
    }
}

const COMMIT_ONLY: &str = "application/vnd.github.sha";
const JSON: &str = "application/vnd.github+json";
const RAW: &str = "application/vnd.github.raw+json";

fn is_commit(s: &str) -> bool {
    (40..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

impl GitHub {
    /// `None` when GitHub knows no such thing.
    async fn get(&self, base: &str, path: &[&str], query: &[(&str, &str)], accept: &str, most: usize) -> Result<Option<Vec<u8>>, String> {
        let same_host = redirect::Policy::custom(|next| {
            let from = next.previous().last().and_then(Url::host_str);
            if next.previous().len() < 4 && next.url().host_str() == from {
                next.follow() // a repository that got another name
            } else {
                next.stop()
            }
        });
        let time = Duration::from_secs(if most == MAX_ZIP { 60 } else { 10 });
        let client = reqwest::Client::builder().redirect(same_host).user_agent("hud-app").timeout(time).build().map_err(|_| NO_ANSWER)?;
        let mut url = Url::parse(base).map_err(|_| NO_ANSWER)?;
        url.path_segments_mut().map_err(|()| NO_ANSWER)?.extend(path);
        let mut resp = client.get(url).query(query).header("Accept", accept).send().await.map_err(|_| NO_ANSWER)?;
        match resp.status().as_u16() {
            200 => {}
            404 | 409 | 422 => return Ok(None),
            403 | 429 => return Err("GitHub answers only so many questions an hour. Try again later.".into()),
            _ => return Err(NO_ANSWER.into()),
        }
        let mut bytes = Vec::new();
        while let Some(part) = resp.chunk().await.map_err(|_| NO_ANSWER)? {
            if bytes.len() + part.len() > most {
                return Err("The repository is larger than 25 MB.".into());
            }
            bytes.extend_from_slice(&part);
        }
        Ok(Some(bytes))
    }

    async fn ask(&self, repo: &Repo, path: &[&str], query: &[(&str, &str)], accept: &str) -> Result<Option<Vec<u8>>, String> {
        self.get(&self.api, &[&["repos", &repo.owner, &repo.name], path].concat(), query, accept, 1024 * 1024).await
    }

    async fn json(&self, repo: &Repo, path: &[&str], query: &[(&str, &str)]) -> Result<Option<Value>, String> {
        Ok(self.ask(repo, path, query, JSON).await?.and_then(|b| serde_json::from_slice(&b).ok()))
    }

    /// `name`: `heads/<branch>`, `tags/<tag>` or a commit.
    async fn commit(&self, repo: &Repo, name: &str) -> Result<Option<String>, String> {
        let got = self.ask(repo, &["commits", name], &[], COMMIT_ONLY).await?;
        Ok(got.and_then(|b| String::from_utf8(b).ok()).map(|s| s.trim().to_string()).filter(|s| is_commit(s)))
    }

    /// The exact state that a link means now.
    pub async fn find(&self, repo: &Repo, at: &At) -> Result<Found, String> {
        let (commit, folder, follows, release) = match at {
            At::Newest => match self.newest_release(repo).await? {
                Some((tag, commit)) => (commit, String::new(), Some("releases".to_string()), Some(tag)),
                None => {
                    let nothing = || format!("There is no public repository at {}.", repo.link(""));
                    let about = self.json(repo, &[], &[]).await?.ok_or_else(nothing)?;
                    let main = about["default_branch"].as_str().ok_or(NO_ANSWER)?;
                    let commit = self.commit(repo, &format!("heads/{main}")).await?.ok_or("The repository is empty.")?;
                    (commit, String::new(), Some(format!("branch {main}")), None)
                }
            },
            At::Tag(tag) => {
                let commit = self.commit(repo, &format!("tags/{tag}")).await?;
                (commit.ok_or_else(|| format!("There is no tag {tag} in {}.", repo.link("")))?, String::new(), None, Some(tag.clone()))
            }
            At::Tree(parts) => {
                let (commit, taken, follows) = self.tree(repo, parts).await?;
                (commit, parts[taken..].join("/"), follows, None)
            }
        };
        let commit = self.last_change(repo, commit, &folder).await?;
        Ok(Found { commit, folder, follows, release })
    }

    async fn newest_release(&self, repo: &Repo) -> Result<Option<(String, String)>, String> {
        let Some(tag) = self.json(repo, &["releases", "latest"], &[]).await?.and_then(|r| r["tag_name"].as_str().map(String::from)) else { return Ok(None) };
        Ok(self.commit(repo, &format!("tags/{tag}")).await?.map(|c| (tag, c)))
    }

    /// The commit, how many parts name the branch, tag or commit, and what it is updated from.
    async fn tree(&self, repo: &Repo, parts: &[String]) -> Result<(String, usize, Option<String>), String> {
        for n in 1..=parts.len().min(5) {
            let name = parts[..n].join("/");
            if let Some(c) = self.commit(repo, &format!("heads/{name}")).await? {
                return Ok((c, n, Some(format!("branch {name}"))));
            }
            if let Some(c) = self.commit(repo, &format!("tags/{name}")).await? {
                return Ok((c, n, None));
            }
            if n == 1 && is_commit(&name) {
                if let Some(c) = self.commit(repo, &name).await? {
                    return Ok((c, n, None));
                }
            }
        }
        Err(format!("There is no such branch, tag or folder in {}.", repo.link("")))
    }

    /// For a folder: the last commit that changed it, so work elsewhere in the repository is no update.
    async fn last_change(&self, repo: &Repo, commit: String, folder: &str) -> Result<String, String> {
        if folder.is_empty() {
            return Ok(commit);
        }
        let log = self.json(repo, &["commits"], &[("sha", &commit), ("path", folder), ("per_page", "1")]).await?;
        let last = log.as_ref().and_then(|l| l[0]["sha"].as_str()).filter(|s| is_commit(s));
        last.map(String::from).ok_or_else(|| format!("There is no folder {folder} in {}.", repo.link("")))
    }

    /// The state that an installed add-on would be updated to: `follows` as in [`Found`].
    pub async fn newest(&self, repo: &Repo, folder: &str, follows: &str) -> Result<Option<Found>, String> {
        let (commit, release) = match follows.strip_prefix("branch ") {
            Some(branch) => (self.commit(repo, &format!("heads/{branch}")).await?, None),
            None => self.newest_release(repo).await?.map_or((None, None), |(tag, c)| (Some(c), Some(tag))),
        };
        let Some(commit) = commit else { return Ok(None) };
        let commit = self.last_change(repo, commit, folder).await?;
        Ok(Some(Found { commit, folder: folder.into(), follows: Some(follows.into()), release }))
    }

    /// The version that its `module.json` names.
    pub async fn version(&self, repo: &Repo, found: &Found) -> Result<Option<String>, String> {
        let path: Vec<&str> = ["contents"].into_iter().chain(found.folder.split('/').filter(|p| !p.is_empty())).chain(["module.json"]).collect();
        let raw = self.ask(repo, &path, &[("ref", &found.commit)], RAW).await?;
        let manifest: Option<Value> = raw.and_then(|b| serde_json::from_slice(&b).ok());
        Ok(manifest.and_then(|m| m["version"].as_str().map(String::from)))
    }

    /// The repository at that commit, as a zip file.
    pub async fn download(&self, repo: &Repo, commit: &str) -> Result<Vec<u8>, String> {
        self.get(&self.files, &[&repo.owner, &repo.name, "zip", commit], &[], "*/*", MAX_ZIP).await?.ok_or_else(|| NO_ANSWER.into())
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::testing::site;
    use super::*;

    fn repo() -> Repo {
        Repo { owner: "someone".into(), name: "hud-weather".into() }
    }

    fn tree(parts: &[&str]) -> At {
        At::Tree(parts.iter().map(|s| s.to_string()).collect())
    }

    #[test]
    fn reads_the_links_people_paste() {
        for (typed, at) in [
            ("https://github.com/someone/hud-weather", At::Newest),
            (" github.com/someone/hud-weather/ ", At::Newest),
            ("http://www.github.com/someone/hud-weather.git", At::Newest),
            ("git@github.com:someone/hud-weather.git", At::Newest),
            ("https://github.com/someone/hud-weather?tab=readme-ov-file#install", At::Newest),
            ("https://github.com/someone/hud-weather/releases", At::Newest),
            ("https://github.com/someone/hud-weather/releases/latest", At::Newest),
            ("https://github.com/someone/hud-weather/releases/tag/v1.2", At::Tag("v1.2".into())),
            ("https://github.com/someone/hud-weather/tree/main", tree(&["main"])),
            ("https://github.com/someone/hud-weather/tree/fix/rain/add%20ons/weather", tree(&["fix", "rain", "add ons", "weather"])),
        ] {
            assert_eq!(parse(typed), Ok(Source::GitHub(repo(), at)), "{typed}");
        }
        for bad in [
            "https://github.com/someone", "https://github.com/", "https://github.com/someone/..", "https://github.com/some%2Fone/x", "https://github.com/a/b/tree/../x",
            "https://github.com/a/b/issues/3", "https://github.com/a/b/tree", "https://evil.com/github.com/a/b", "https://github.com.evil.com/a/b",
            "file:///etc", "someone/hud-weather", "", "weather",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn reads_paths_as_windows_and_mac_copy_them() {
        let d = tempfile::tempdir().unwrap();
        let (dir, file) = (d.path().join("my add-on"), d.path().join("Weather 1.ZIP"));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(&file, "x").unwrap();
        std::fs::write(d.path().join("x.txt"), "x").unwrap();
        assert_eq!(parse(&format!("\"{}\"", dir.display())), Ok(Source::Folder(dir.clone())));
        assert_eq!(parse(&format!(" {} ", dir.display())), Ok(Source::Folder(dir)));
        assert_eq!(parse(&file.display().to_string()), Ok(Source::Zip(file)));
        assert!(parse(&d.path().join("x.txt").display().to_string()).unwrap_err().contains("not a zip"));
        assert!(parse(&d.path().join("gone").display().to_string()).unwrap_err().contains("nothing at"));
    }

    pub fn answer(status: &str, body: &[u8]) -> Vec<u8> {
        [format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes(), body].concat()
    }

    /// A GitHub with these answers; everything else is not found.
    async fn github(known: Vec<(&'static str, String)>) -> GitHub {
        let (at, _) = site(move |path| match known.iter().find(|(p, _)| *p == path) {
            Some((_, body)) => answer("200 OK", body.as_bytes()),
            None => answer("404 Not Found", b"{}"),
        })
        .await;
        GitHub { api: format!("http://{at}"), files: format!("http://{at}/files") }
    }

    fn commit(n: char) -> String {
        n.to_string().repeat(40)
    }

    const HEAD: &str = "/repos/someone/hud-weather";

    #[tokio::test]
    async fn newest_release_else_the_main_branch() {
        let hub = github(vec![("/repos/someone/hud-weather/releases/latest", r#"{"tag_name": "v1.2"}"#.into()), ("/repos/someone/hud-weather/commits/tags%2Fv1.2", commit('a'))]).await;
        let found = hub.find(&repo(), &At::Newest).await.unwrap();
        assert_eq!(found, Found { commit: commit('a'), folder: "".into(), follows: Some("releases".into()), release: Some("v1.2".into()) });
        let hub = github(vec![(HEAD, r#"{"default_branch": "trunk"}"#.into()), ("/repos/someone/hud-weather/commits/heads%2Ftrunk", commit('b'))]).await;
        let found = hub.find(&repo(), &At::Newest).await.unwrap();
        assert_eq!(found, Found { commit: commit('b'), folder: "".into(), follows: Some("branch trunk".into()), release: None });
        assert_eq!(hub.newest(&repo(), "", "branch trunk").await.unwrap(), Some(found));
        assert_eq!(hub.newest(&repo(), "", "releases").await.unwrap(), None);
        assert!(github(vec![]).await.find(&repo(), &At::Newest).await.unwrap_err().contains("no public repository at github.com/someone/hud-weather"));
    }

    #[tokio::test]
    async fn a_tag_never_updates() {
        let hub = github(vec![("/repos/someone/hud-weather/commits/tags%2Fv1", commit('a'))]).await;
        for at in [At::Tag("v1".into()), tree(&["v1"])] {
            let found = hub.find(&repo(), &at).await.unwrap();
            assert_eq!((found.commit, found.follows), (commit('a'), None));
        }
        assert!(hub.find(&repo(), &At::Tag("v2".into())).await.unwrap_err().contains("no tag v2"));
    }

    #[tokio::test]
    async fn a_branch_with_a_slash_and_a_folder() {
        let log = |c: char| format!(r#"[{{"sha": "{}"}}]"#, commit(c));
        let hub = github(vec![
            ("/repos/someone/hud-weather/commits/heads%2Ffix%2Frain", commit('a')),
            ("/repos/someone/hud-weather/commits?sha=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa&path=addons%2Fweather&per_page=1", log('c')),
            ("/repos/someone/hud-weather/commits?sha=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa&path=nope&per_page=1", "[]".into()),
            ("/repos/someone/hud-weather/contents/addons/weather/module.json?ref=cccccccccccccccccccccccccccccccccccccccc", r#"{"version": "1.3"}"#.into()),
        ])
        .await;
        let found = hub.find(&repo(), &tree(&["fix", "rain", "addons", "weather"])).await.unwrap();
        assert_eq!(found, Found { commit: commit('c'), folder: "addons/weather".into(), follows: Some("branch fix/rain".into()), release: None });
        assert_eq!(hub.version(&repo(), &found).await.unwrap().as_deref(), Some("1.3"));
        assert!(hub.find(&repo(), &tree(&["fix", "rain", "nope"])).await.unwrap_err().contains("no folder nope"));
        assert!(hub.find(&repo(), &tree(&["main"])).await.unwrap_err().contains("no such branch"));
    }

    #[tokio::test]
    async fn says_when_github_has_had_enough() {
        let (at, _) = site(|_| answer("403 Forbidden", b"{}")).await;
        let hub = GitHub { api: format!("http://{at}"), files: format!("http://{at}") };
        assert!(hub.find(&repo(), &At::Newest).await.unwrap_err().contains("an hour"));
    }

    #[tokio::test]
    async fn a_download_stays_with_github_and_has_a_limit() {
        let (elsewhere, asked) = site(|_| answer("200 OK", b"zip")).await;
        // the same machine by another name: only the names are compared
        let moved = format!("HTTP/1.1 302 Found\r\nLocation: http://localhost:{}/x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", elsewhere.port());
        let (at, _) = site(move |path| match path {
            "/files/someone/hud-weather/zip/moved" => moved.clone().into_bytes(),
            "/files/someone/hud-weather/zip/big" => answer("200 OK", &vec![0; MAX_ZIP + 1]),
            _ => answer("200 OK", b"zip"),
        })
        .await;
        let hub = GitHub { api: format!("http://{at}"), files: format!("http://{at}/files") };
        assert_eq!(hub.download(&repo(), "x").await.unwrap(), b"zip");
        assert!(hub.download(&repo(), "moved").await.is_err());
        assert!(asked.lock().unwrap().is_empty(), "a download from somewhere else");
        assert!(hub.download(&repo(), "big").await.unwrap_err().contains("25 MB"));
    }
}
