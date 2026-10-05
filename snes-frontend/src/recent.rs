//! The games played most recently, newest first, for the library's RECENT tab:
//! `<cache dir>/mulberry/recent.toml`. (The library index keeps only the single last-played
//! game in view, so the list lives here.) Favourites are a setting, since they are the user's
//! choice and the cache may be cleared.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Games kept in the list.
pub const KEEP: usize = 30;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Played {
    path: PathBuf,
    /// Unix seconds of the last start.
    at: i64,
}

#[derive(Default, Serialize, Deserialize)]
struct File {
    #[serde(default)]
    played: Vec<Played>,
}

#[derive(Clone, Debug, Default)]
pub struct Recent {
    file: Option<PathBuf>,
    played: Vec<Played>,
}

impl Recent {
    /// The list in `file` (`None`: kept in memory only). Games whose file is gone are dropped.
    pub fn load(file: Option<PathBuf>) -> Recent {
        let mut played = file
            .as_deref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|t| toml::from_str::<File>(&t).ok())
            .map(|f| f.played)
            .unwrap_or_default();
        played.retain(|p| p.path.exists());
        played.sort_by_key(|p| std::cmp::Reverse(p.at));
        played.truncate(KEEP);
        Recent { file, played }
    }

    /// Newest first.
    pub fn paths(&self) -> Vec<PathBuf> {
        self.played.iter().map(|p| p.path.clone()).collect()
    }

    /// `rom` was started at `at`: it moves to the front.
    pub fn touch(&mut self, rom: &Path, at: i64) {
        self.played.retain(|p| p.path != rom);
        self.played.insert(0, Played { path: rom.to_path_buf(), at });
        self.played.truncate(KEEP);
        if let Some(f) = &self.file {
            let text = toml::to_string(&File { played: self.played.clone() }).unwrap_or_default();
            if let Some(dir) = f.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(e) = std::fs::write(f, text) {
                eprintln!("recent games: {}: {e}", f.display());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_first_capped_and_pruned() {
        let dir = std::env::temp_dir().join(format!("mulberry-recent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let roms: Vec<PathBuf> = (0..KEEP + 3).map(|i| dir.join(format!("Game {i}.sfc"))).collect();
        for r in &roms {
            std::fs::write(r, b"x").unwrap();
        }
        let file = dir.join("cache").join("recent.toml");
        let mut r = Recent::load(Some(file.clone()));
        assert!(r.paths().is_empty());
        for (i, rom) in roms.iter().enumerate() {
            r.touch(rom, 100 + i as i64);
        }
        r.touch(&roms[5], 1_000);
        let back = Recent::load(Some(file.clone()));
        let p = back.paths();
        assert_eq!(p.len(), KEEP);
        assert_eq!(p[0], roms[5], "played again: first");
        assert_eq!(p[1], roms[KEEP + 2]);
        assert!(!p.contains(&roms[0]), "the oldest fall off");
        std::fs::remove_file(&roms[KEEP + 2]).unwrap();
        assert!(!Recent::load(Some(file)).paths().contains(&roms[KEEP + 2]), "deleted games are dropped");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
