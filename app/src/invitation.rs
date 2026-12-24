//! The invitation as a file: a copy of this program with the code in its name. Whoever opens it
//! has the program and the invitation at once, and only has to agree.

use std::io;
use std::path::{Path, PathBuf};
use together_link::{Friend, Link};

/// Its own folder, so that nothing else is ever removed.
fn folder() -> io::Result<PathBuf> {
    Ok(crate::camera::folder()?.join("invitation"))
}

fn make_in(folder: &Path, program: &Path, code: &str) -> io::Result<PathBuf> {
    // The code begins with the name of the program already.
    let name = format!("T{}.exe", code.get(1..).unwrap_or_default());
    let path = folder.join(name);
    // The same invitation again: the file may be on its way to the friend just now.
    let size = |p: &Path| std::fs::metadata(p).map(|m| m.len());
    if size(&path).is_ok_and(|s| size(program).is_ok_and(|p| p == s)) {
        return Ok(path);
    }
    sweep_in(folder);
    std::fs::create_dir_all(folder)?;
    let part = path.with_extension("part");
    std::fs::copy(program, &part)?;
    std::fs::rename(&part, &path)?;
    Ok(path)
}

fn sweep_in(folder: &Path) {
    for path in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = path.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if Link::code_in(name).is_some() {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// The file for the friend.
pub fn make(code: &str) -> io::Result<PathBuf> {
    make_in(&folder()?, &std::env::current_exe()?, code)
}

/// The invitation was used or taken back.
pub fn sweep() {
    if let Ok(f) = folder() {
        sweep_in(&f);
    }
}

/// The invitation this program was opened with.
pub fn received() -> Option<(String, Friend)> {
    let exe = std::env::current_exe().ok()?;
    Link::code_in(exe.file_name()?.to_str()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use together_link::{Key, MemoryLookup, News, Reach};

    fn code() -> (String, Friend) {
        let (tx, rx) = std::sync::mpsc::channel();
        let key = Key::new();
        let friend = key.friend();
        let here = Reach::Here(MemoryLookup::new());
        let tell = std::sync::Arc::new(move |n| drop(tx.send(n)));
        let link = Link::start(key, None, None, here, tell).unwrap();
        link.invite();
        loop {
            if let News::Invite(code) = rx.recv().unwrap() {
                return (code, friend);
            }
        }
    }

    #[test]
    fn the_file_carries_the_code_and_nothing_else_is_touched() {
        let dir = std::env::temp_dir().join(format!("together-invitation-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("program");
        std::fs::write(&program, b"a program").unwrap();
        let (code, friend) = code();
        let out = dir.join("out");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("letter.txt"), b"mine").unwrap();
        let one = make_in(&out, &program, &code).unwrap();
        assert_eq!(std::fs::read(&one).unwrap(), b"a program");
        let name = one.file_name().unwrap().to_str().unwrap();
        assert!(name.starts_with("Together-"), "{name}");
        assert_eq!(Link::code_in(name), Some((code.clone(), friend)));
        assert_eq!(make_in(&out, &program, &code).unwrap(), one, "again");
        sweep_in(&out);
        assert!(!one.exists() && out.join("letter.txt").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
