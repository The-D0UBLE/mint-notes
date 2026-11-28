use ignore::WalkBuilder;
use std::collections::HashMap;
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A note's identity: (folder index, path inside the folder with `/` separators).
pub type Key = (usize, String);

pub struct Folder {
    pub label: String,
    pub dir: PathBuf,
}

impl Folder {
    pub fn new(label: Option<String>, dir: PathBuf) -> Folder {
        let label = label.unwrap_or_else(|| {
            dir.file_name().map_or_else(|| dir.display().to_string(), |n| n.to_string_lossy().into_owned())
        });
        Folder { label, dir }
    }
}

/// So a file gets written back the way it was read.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Format {
    pub crlf: bool,
    pub bom: bool,
    /// Not valid UTF-8: shown, never saved.
    pub readonly: bool,
}

pub struct Note {
    pub folder: usize,
    pub rel: String,
    pub name: String, // file stem
    pub path: Option<PathBuf>, // None = ghost (linked to, but no file)
    pub mtime: SystemTime,
    size: u64,
    pub text: String, // `\n` line endings
    pub fmt: Format,
    pub links: Vec<usize>,
    pub backlinks: Vec<usize>,
}

impl Note {
    pub fn ghost(&self) -> bool {
        self.path.is_none()
    }

    pub fn key(&self) -> Key {
        (self.folder, self.rel.clone())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Link {
    /// By file stem, anywhere in the folder.
    Wiki(String),
    /// Relative to the linking file, leading `/` means the folder root.
    Rel(String),
}

#[derive(Default)]
pub struct Vault {
    pub folders: Vec<Folder>,
    pub notes: Vec<Note>, // real notes newest first, then ghosts
    index: HashMap<Key, usize>, // lowercased rel path
    stems: HashMap<Key, usize>, // lowercased stem, newest wins
}

pub const WELCOME: &str = "# Welcome

Every `.md` file in this folder (and its subfolders) is a note.
You are looking at its markdown source; type to edit, it saves as you go.
Link notes by putting a name in double square brackets:

```
[[name]]   [[name|shown text]]   [[name#heading]]
```

For example, this links to [[ideas]], which does not exist yet.
It shows dimmed (a ghost). Put the cursor on it and press `Ctrl+Enter`
(or `Ctrl+click` it) to open it; it is created once you type in it.
Ordinary relative links like `[setup](docs/setup.md)` work too.

More folders (git repos, docs) go in `folders.txt` in this folder,
one per line, optionally as `label = path`. Each shows as its own web.

## Keys

- `Ctrl+Shift+V` toggle the rendered preview, where links are clickable
- `Ctrl+Enter` follow the link under the cursor, `Alt+Left` go back
- `Ctrl+P` find a note, `Ctrl+N` new note
- `Ctrl+G` graph full window; in the graph click a note to open it,
  drag notes around, scroll to zoom, drag the background to pan
- `Ctrl+C` quit (with text selected in the editor it copies instead)
";

fn lower(k: &Key) -> Key {
    (k.0, k.1.to_lowercase())
}

fn stem(rel: &str) -> String {
    Path::new(rel).file_stem().map_or_else(String::new, |s| s.to_string_lossy().into_owned())
}

fn is_md(p: &Path) -> bool {
    p.extension().is_some_and(|x| x.eq_ignore_ascii_case("md"))
}

impl Vault {
    /// Honours .gitignore, skips hidden entries. Files with the same mtime and size as in `prev`
    /// aren't re-read.
    pub fn scan(folders: Vec<Folder>, prev: Vec<Note>) -> Vault {
        let mut cache: HashMap<PathBuf, Note> = prev.into_iter().filter_map(|n| Some((n.path.clone()?, n))).collect();
        let mut notes = Vec::new();
        for (f, folder) in folders.iter().enumerate() {
            for e in WalkBuilder::new(&folder.dir).require_git(false).build().flatten() {
                if !is_md(e.path()) || !e.file_type().is_some_and(|t| t.is_file()) {
                    continue;
                }
                let Ok(meta) = e.metadata() else { continue };
                let (mtime, size) = (meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), meta.len());
                let path = e.into_path();
                let Ok(rel) = path.strip_prefix(&folder.dir).map(|r| r.to_string_lossy().replace('\\', "/")) else {
                    continue;
                };
                let (text, fmt) = match cache.remove(&path) {
                    Some(n) if n.mtime == mtime && n.size == size => (n.text, n.fmt),
                    _ => match fs::read(&path) {
                        Ok(b) => decode(&b),
                        Err(_) => continue, // locked/unreadable: skip
                    },
                };
                let name = stem(&rel);
                notes.push(Note { folder: f, rel, name, path: Some(path), mtime, size, text, fmt, links: vec![], backlinks: vec![] });
            }
        }
        notes.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| (a.folder, &a.rel).cmp(&(b.folder, &b.rel))));
        let mut v = Vault { folders, notes, ..Default::default() };
        for i in 0..v.notes.len() {
            v.add_index(i);
        }
        for i in 0..v.notes.len() {
            let from = v.notes[i].key();
            let targets: Vec<Key> = parse_links(&v.notes[i].text).iter().filter_map(|l| v.resolve(&from, l)).collect();
            for t in targets {
                let j = v.find(&t).unwrap_or_else(|| {
                    v.notes.push(Note {
                        folder: t.0,
                        name: stem(&t.1),
                        rel: t.1,
                        path: None,
                        mtime: SystemTime::UNIX_EPOCH,
                        size: 0,
                        text: String::new(),
                        fmt: Format::default(),
                        links: vec![],
                        backlinks: vec![],
                    });
                    v.add_index(v.notes.len() - 1);
                    v.notes.len() - 1
                });
                if j != i && !v.notes[i].links.contains(&j) {
                    v.notes[i].links.push(j);
                    v.notes[j].backlinks.push(i);
                }
            }
        }
        v
    }

    fn add_index(&mut self, i: usize) {
        let n = &self.notes[i];
        self.index.entry(lower(&(n.folder, n.rel.clone()))).or_insert(i);
        self.stems.entry((n.folder, n.name.to_lowercase())).or_insert(i);
    }

    pub fn find(&self, key: &Key) -> Option<usize> {
        self.index.get(&lower(key)).copied()
    }

    /// Where a link in note `from` points. Never leaves `from`'s folder; None for a path above it.
    pub fn resolve(&self, from: &Key, link: &Link) -> Option<Key> {
        let f = from.0;
        let rel = match link {
            Link::Wiki(name) => match self.stems.get(&(f, name.to_lowercase())) {
                Some(&i) => return Some(self.notes[i].key()),
                None => join(&from.1, &format!("{name}.md"))?, // a new note goes next to the linking one
            },
            Link::Rel(p) => join(&from.1, p)?,
        };
        Some(self.find(&(f, rel.clone())).map_or((f, rel), |i| self.notes[i].key()))
    }

    /// The existing file, or where it'll be written once you type in it.
    pub fn path_for(&self, key: &Key) -> Result<PathBuf, String> {
        if let Some(p) = self.find(key).and_then(|i| self.notes[i].path.clone()) {
            return Ok(p);
        }
        if !key.1.split('/').all(valid_name) {
            return Err(format!("invalid note name: {}", key.1));
        }
        Ok(self.folders[key.0].dir.join(key.1.replace('/', std::path::MAIN_SEPARATOR_STR)))
    }
}

/// `target` relative to the file `from` (both `/`-separated inside a folder); None if it climbs out.
fn join(from: &str, target: &str) -> Option<String> {
    let mut parts: Vec<&str> = if target.starts_with('/') { vec![] } else { from.split('/').collect() };
    parts.pop(); // the file name of `from` (or the empty root)
    for c in target.split(['/', '\\']) {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            c => parts.push(c),
        }
    }
    Some(parts.join("/"))
}

/// Normalised text and how to save it back.
pub fn decode(bytes: &[u8]) -> (String, Format) {
    let bom = bytes.starts_with(b"\xEF\xBB\xBF");
    let body = &bytes[if bom { 3 } else { 0 }..];
    let (text, readonly) = match std::str::from_utf8(body) {
        Ok(s) => (s.to_string(), false),
        Err(_) => (String::from_utf8_lossy(body).into_owned(), true),
    };
    let crlf = text.find('\n').is_some_and(|i| text[..i].ends_with('\r')); // the first line ending decides
    let text = if crlf { text.replace("\r\n", "\n") } else { text };
    (text, Format { crlf, bom, readonly })
}

/// LF files are written as-is, CRLF files get CRLF everywhere.
pub fn encode(text: &str, f: Format) -> Vec<u8> {
    let mut out = if f.bom { b"\xEF\xBB\xBF".to_vec() } else { vec![] };
    if f.crlf {
        out.extend_from_slice(text.replace("\r\n", "\n").replace('\n', "\r\n").as_bytes());
    } else {
        out.extend_from_slice(text.as_bytes());
    }
    out
}

// folders.txt: one per line, `#` comments, optional `label = path`, `~` for the profile
pub fn parse_folders(text: &str, base: &Path, profile: &Path) -> (Vec<Folder>, Vec<String>) {
    let (mut ok, mut missing) = (vec![], vec![]);
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let (label, path) = match line.split_once('=') {
            Some((l, p)) => (Some(l.trim().to_string()).filter(|l| !l.is_empty()), p.trim()),
            None => (None, line),
        };
        let path = path.trim_matches('"');
        let dir = match path.strip_prefix('~') {
            Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => profile.join(rest.trim_start_matches(['/', '\\'])),
            _ => base.join(path),
        };
        let dir = std::path::absolute(&dir).unwrap_or(dir);
        if dir.is_dir() {
            ok.push(Folder::new(label, dir));
        } else {
            missing.push(path.to_string());
        }
    }
    (ok, missing)
}

/// Rewrites link k to `<note:k>` so the preview can open it.
pub fn preview_markdown(text: &str, ghost: impl Fn(&Link) -> bool) -> String {
    let mut out = String::with_capacity(text.len() + 64);
    let mut fenced = false;
    let mut k = 0;
    for line in text.split_inclusive('\n') {
        if is_fence(line) {
            fenced = !fenced;
        } else if !fenced {
            let mut last = 0;
            for (link, shown, r) in links_in(line) {
                out.push_str(&line[last..r.start]);
                let shown = if ghost(&link) { format!("*{shown}*") } else { shown };
                out.push_str(&format!("[{shown}](<note:{k}>)"));
                k += 1;
                last = r.end;
            }
            out.push_str(&line[last..]);
            continue;
        }
        out.push_str(line);
    }
    out
}

pub fn template(name: &str) -> String {
    format!("# {name}\n\n")
}

/// `cursor` is a char index, not a byte index.
pub fn link_at(text: &str, cursor: usize) -> Option<Link> {
    let at = text.char_indices().nth(cursor).map_or(text.len(), |(b, _)| b);
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    let col = at - start;
    links_in(&text[start..end]).into_iter().find(|(_, _, r)| r.start <= col && col <= r.end).map(|(t, _, _)| t)
}

pub fn parse_links(text: &str) -> Vec<Link> {
    let mut out = Vec::new();
    let mut fenced = false;
    for line in text.lines() {
        if is_fence(line) {
            fenced = !fenced;
            continue;
        }
        if !fenced {
            out.extend(links_in(line).into_iter().map(|(t, _, _)| t));
        }
    }
    out
}

pub fn is_fence(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("```") || t.starts_with("~~~")
}

/// Wikilinks and .md links in one line, with byte ranges
pub fn links_in(line: &str) -> Vec<(Link, String, Range<usize>)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(s) = line[from..].find('[').map(|s| s + from) {
        from = s + 1;
        if line[s..].starts_with("[[") {
            let Some(e) = line[s + 2..].find("]]").map(|e| e + s + 2) else { break };
            let inner = &line[s + 2..e];
            let (target, alias) = inner.split_once('|').unwrap_or((inner, inner));
            let target = target.split('#').next().unwrap_or("");
            let target = target.rsplit('/').next().unwrap_or("").trim();
            let target = target.strip_suffix(".md").unwrap_or(target);
            if !target.is_empty() {
                out.push((Link::Wiki(target.to_string()), alias.to_string(), s..e + 2));
            }
            from = e + 2;
            continue;
        }
        if line[..s].ends_with('!') {
            continue; // image
        }
        let Some(e) = line[s + 1..].find(']').map(|e| e + s + 1) else { break };
        let Some(rest) = line[e + 1..].strip_prefix('(') else { continue };
        let at = e + 2;
        let (dest, close) = match rest.strip_prefix('<') {
            Some(r) => {
                let Some(g) = r.find('>') else { continue };
                let Some(c) = r[g..].find(')') else { continue };
                (&r[..g], at + 1 + g + c)
            }
            None => {
                let Some(c) = rest.find(')') else { continue };
                (rest[..c].split_whitespace().next().unwrap_or(""), at + c) // drop a "title"
            }
        };
        if let Some(t) = rel_target(dest) {
            out.push((Link::Rel(t), line[s + 1..e].to_string(), s..close + 1));
            from = close + 1;
        }
    }
    out
}

/// None unless it points at a local .md file.
fn rel_target(dest: &str) -> Option<String> {
    let path = dest.split(['#', '?']).next().unwrap_or("");
    if path.is_empty() || path.contains(':') || path.starts_with("//") {
        return None;
    }
    let path = percent_decode(path);
    is_md(Path::new(&path)).then_some(path)
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = s.get(i + 1..i + 3).filter(|h| b[i] == b'%' && h.bytes().all(|c| c.is_ascii_hexdigit()));
        if let Some(h) = hex {
            out.push(u8::from_str_radix(h, 16).unwrap());
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn valid_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit());
    !name.trim().is_empty()
        && !reserved
        && !name.ends_with(['.', ' '])
        && !name.chars().any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c))
}

#[cfg(test)]
pub fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("notes-test-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wiki(s: &str) -> Link {
        Link::Wiki(s.into())
    }
    fn rel(s: &str) -> Link {
        Link::Rel(s.into())
    }
    fn one(d: &Path) -> Vault {
        Vault::scan(vec![Folder::new(None, d.to_path_buf())], vec![])
    }
    fn key(f: usize, r: &str) -> Key {
        (f, r.to_string())
    }

    #[test]
    fn link_parsing() {
        let t = "see [[Plain]] and [[target|Alias]] and [[Head#Section]]\n```\n[[InCode]]\n[x](code.md)\n```\nafter [[sub/Deep.md]]";
        assert_eq!(parse_links(t), [wiki("Plain"), wiki("target"), wiki("Head"), wiki("Deep")]);
        assert_eq!(links_in("x [[a|b]]")[0].1, "b");
    }

    #[test]
    fn relative_link_parsing() {
        let t = "[a](other.md) [b](../guide/setup.md#section) [c](<path with spaces.md>) [d](my%20doc.md \"title\")\n\
                 [web](https://x.org/a.md) [m](mailto:a@b.md) [anchor](#top) ![img](pic.md) [png](pic.png) [Up](Sub/X.MD)";
        assert_eq!(
            parse_links(t),
            [rel("other.md"), rel("../guide/setup.md"), rel("path with spaces.md"), rel("my doc.md"), rel("Sub/X.MD")]
        );
        let l = links_in("go [here](a.md) now");
        assert_eq!((l[0].1.as_str(), l[0].2.clone()), ("here", 3..15));
        assert_eq!(link_at("x [y](z.md)", 4), Some(rel("z.md")));
        assert_eq!(join("docs/api/a.md", "../guide/b.md").as_deref(), Some("docs/guide/b.md"));
        assert_eq!(join("docs/a.md", "/top.md").as_deref(), Some("top.md"));
        assert_eq!(join("a.md", "../out.md"), None);
    }

    #[test]
    fn preview_links() {
        let t = "a [[Real|shown]] b [[gone]]\n```\n[[code]]\n```\n[[sub/x.md]] [doc](d.md)";
        let md = preview_markdown(t, |l| *l == wiki("gone"));
        assert_eq!(md, "a [shown](<note:0>) b [*gone*](<note:1>)\n```\n[[code]]\n```\n[sub/x.md](<note:2>) [doc](<note:3>)");
    }

    #[test]
    fn link_under_cursor() {
        let t = "first [[one]]\nsé [[two|2]] and [[three]]";
        let at = |s: &str| t.find(s).map(|b| t[..b].chars().count()).unwrap();
        assert_eq!(link_at(t, at("[[one")), Some(wiki("one")));
        assert_eq!(link_at(t, at("one]]") + 5), Some(wiki("one"))); // just after ]]
        assert_eq!(link_at(t, at("two")), Some(wiki("two")));
        assert_eq!(link_at(t, at("three")), Some(wiki("three")));
        assert_eq!(link_at(t, at("and")), None);
        assert_eq!(link_at(t, 0), None);
        assert_eq!(link_at(t, t.chars().count()), Some(wiki("three"))); // cursor at the very end
    }

    #[test]
    fn graph_building() {
        let d = temp_dir("graph");
        fs::create_dir_all(d.join("sub")).unwrap();
        fs::create_dir_all(d.join("docs/guide")).unwrap();
        fs::write(d.join("a.md"), "[[B]] [[missing]] [s](docs/guide/setup.md) [gone](docs/nope.md#x)").unwrap();
        fs::write(d.join("sub").join("b.md"), "[[A]] [[later]]").unwrap();
        fs::write(d.join("docs/guide/setup.md"), "[up](../../a.md)").unwrap();
        let v = one(&d);
        let f = |r: &str| v.find(&key(0, r)).unwrap();
        let (a, b, m, s, g) = (f("a.md"), f("SUB/b.md"), f("missing.md"), f("docs/guide/setup.md"), f("docs/nope.md"));
        assert_eq!(v.notes.len(), 6);
        assert!(v.notes[m].ghost() && v.notes[g].ghost() && !v.notes[b].ghost());
        assert_eq!(v.notes[a].links, [b, m, s, g]);
        assert_eq!(v.notes[b].backlinks, [a]);
        assert_eq!(v.notes[a].backlinks.len(), 2);
        assert!(v.find(&key(0, "sub/later.md")).is_some(), "a wikilink ghost sits next to the linking note");
        assert!(!valid_name("a:b") && !valid_name("con") && valid_name("ok name"));
        assert_eq!(v.path_for(&key(0, "sub/b.md")).unwrap(), d.join("sub").join("b.md"));
        assert_eq!(v.path_for(&key(0, "docs/nope.md")).unwrap(), d.join("docs").join("nope.md"));
        assert!(v.path_for(&key(0, "a:b.md")).is_err());
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn folders_do_not_cross_resolve() {
        let d = temp_dir("cross");
        let (x, y) = (d.join("x"), d.join("y"));
        for p in [&x, &y] {
            fs::create_dir_all(p).unwrap();
            fs::write(p.join("readme.md"), "[[guide]] [g](guide.md)").unwrap();
        }
        fs::write(y.join("guide.md"), "").unwrap();
        let v = Vault::scan(vec![Folder::new(None, x.clone()), Folder::new(Some("why".into()), y.clone())], vec![]);
        assert_eq!(v.folders[0].label, "x");
        let (rx, gy) = (v.find(&key(0, "readme.md")).unwrap(), v.find(&key(1, "guide.md")).unwrap());
        let gx = v.find(&key(0, "guide.md")).unwrap();
        assert!(v.notes[gx].ghost() && !v.notes[gy].ghost());
        assert_eq!(v.notes[rx].links, [gx]);
        assert_eq!(v.resolve(&key(0, "readme.md"), &wiki("guide")), Some(key(0, "guide.md")));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn folders_txt() {
        let d = temp_dir("folders");
        fs::create_dir_all(d.join("repo")).unwrap();
        fs::create_dir_all(d.join("profile").join("work")).unwrap();
        let text = "# comment\n\n  repo  \ndocs = ~/work\n~\\work\ngone = does-not-exist\n";
        let (ok, missing) = parse_folders(text, &d, &d.join("profile"));
        let got: Vec<_> = ok.iter().map(|f| (f.label.as_str(), f.dir.clone())).collect();
        let work = std::path::absolute(d.join("profile").join("work")).unwrap();
        assert_eq!(got, [("repo", std::path::absolute(d.join("repo")).unwrap()), ("docs", work.clone()), ("work", work)]);
        assert_eq!(missing, ["does-not-exist"]);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn line_endings_round_trip() {
        for bytes in [
            &b"# a\r\nb\r\n"[..],
            b"# a\r\nb",
            b"\xEF\xBB\xBF# a\nb\n",
            b"\xEF\xBB\xBF# a\r\nb",
            b"# a\nb",
            b"mixed\nlf first\r\n",
        ] {
            let (mut t, f) = decode(bytes);
            assert!(!f.readonly && (!f.crlf || !t.contains('\r')));
            t.push('x');
            t.pop();
            assert_eq!(encode(&t, f), bytes, "{bytes:?}");
        }
        let (_, f) = decode(b"caf\xE9");
        assert!(f.readonly);
    }

    #[test]
    fn ignored_and_hidden_skipped() {
        let d = temp_dir("ignore");
        for sub in ["build", "node_modules/pkg", ".hidden", "docs"] {
            fs::create_dir_all(d.join(sub)).unwrap();
            fs::write(d.join(sub).join("x.md"), "").unwrap();
        }
        fs::write(d.join(".gitignore"), "build/\nnode_modules/\n").unwrap();
        let v = one(&d);
        let rels: Vec<_> = v.notes.iter().map(|n| n.rel.as_str()).collect();
        assert_eq!(rels, ["docs/x.md"]);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn rescan_reuses_unchanged() {
        let d = temp_dir("rescan");
        fs::write(d.join("a.md"), "one").unwrap();
        let mut v = one(&d);
        v.notes[0].text = "cached".into(); // a re-read would bring back "one"
        let v = Vault::scan(std::mem::take(&mut v.folders), v.notes);
        assert_eq!(v.notes[0].text, "cached");
        fs::remove_dir_all(&d).unwrap();
    }
}
