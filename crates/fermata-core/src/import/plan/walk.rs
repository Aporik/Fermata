use super::{Candidate, Message, Unsupported, base_name, canonical};
use crate::archive::{AttachmentKind, ItemId};
use crate::import::sidecar::{self, Sidecar};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

/// Which files of a folder were picked.
enum Picked {
    All { folders: Vec<String> },
    Files(BTreeSet<String>),
}

fn unreadable(candidates: &Sender<Candidate>, path: &Path) {
    let _ = candidates.send(Candidate {
        media: path.to_owned(),
        folders: vec![],
        sidecars: vec![],
        size: 0,
        unsupported: Some(Unsupported::Unreadable),
        holder: None,
    });
}

/// Lists each picked folder, and the folder of each picked file, and sends the media files and
/// orphans in it. Each media file is sent once, however it was picked.
pub(super) fn collect(
    picked: &[PathBuf],
    archive: &Path,
    held: &(impl Fn(&Path) -> Option<ItemId> + Sync),
    candidates: &Sender<Candidate>,
    results: &Sender<Message>,
) {
    let mut seen = HashSet::new();
    let mut files: BTreeMap<PathBuf, BTreeSet<String>> = BTreeMap::new();
    for path in picked {
        let Ok(resolved) = canonical(path) else {
            unreadable(candidates, path);
            continue;
        };
        if resolved.is_dir() {
            let mut queue = vec![(path.clone(), Vec::new())];
            while let Some((folder, parents)) = queue.pop() {
                let Ok(canonical_folder) = canonical(&folder) else {
                    unreadable(candidates, &folder);
                    continue;
                };
                if canonical_folder.starts_with(archive) {
                    continue;
                }
                let mut folders: Vec<String> = folder_name(&folder).into_iter().collect();
                folders.extend(parents);
                let subfolders = send_folder(
                    &folder,
                    &Picked::All {
                        folders: folders.clone(),
                    },
                    archive,
                    held,
                    &mut seen,
                    candidates,
                    results,
                );
                queue.extend(
                    subfolders
                        .into_iter()
                        .rev()
                        .map(|sub| (sub, folders.clone())),
                );
            }
        } else {
            let folder = path.parent().unwrap_or(Path::new("")).to_owned();
            files.entry(folder).or_default().insert(base_name(path));
        }
    }
    for (folder, names) in files {
        send_folder(
            &folder,
            &Picked::Files(names),
            archive,
            held,
            &mut seen,
            candidates,
            results,
        );
    }
}

/// Sends the media files of one folder with their sidecars, and returns its subfolders.
fn send_folder(
    folder: &Path,
    picked: &Picked,
    archive: &Path,
    held: &(impl Fn(&Path) -> Option<ItemId> + Sync),
    seen: &mut HashSet<PathBuf>,
    candidates: &Sender<Candidate>,
    results: &Sender<Message>,
) -> Vec<PathBuf> {
    let mut names = BTreeSet::new();
    let mut subfolders = Vec::new();
    let Ok(entries) = fs::read_dir(folder) else {
        match picked {
            Picked::All { .. } => unreadable(candidates, folder),
            Picked::Files(files) => {
                for file in files {
                    unreadable(candidates, &folder.join(file));
                }
            }
        }
        return subfolders;
    };
    for entry in entries {
        let Ok(entry) = entry else {
            unreadable(candidates, folder);
            continue;
        };
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            unreadable(candidates, &path);
            continue;
        };
        if file_type.is_dir() {
            subfolders.push(path);
        } else if !file_type.is_symlink() || !path.is_dir() {
            names.insert(base_name(&path));
        }
    }
    subfolders.sort();

    let (wanted, folders) = match picked {
        Picked::All { folders } => (&names, folders.clone()),
        Picked::Files(files) => (files, folder_name(folder).into_iter().collect()),
    };
    let is_media = |name: &&String| sidecar::sidecar_stems(name).is_empty();
    let media: Vec<&String> = wanted.iter().filter(is_media).collect();
    let media_stems: HashSet<&str> = media.iter().map(|name| sidecar::media_stem(name)).collect();
    let mut sidecars: HashMap<&str, Vec<Sidecar>> = HashMap::new();
    for name in &names {
        let stems = sidecar::sidecar_stems(name);
        let owner = stems.iter().find_map(|(stem, kind)| {
            let media = *media_stems.get(stem.as_str())?;
            Some((media, kind))
        });
        let sidecar = |kind: &AttachmentKind| Sidecar {
            path: folder.join(name),
            kind: kind.clone(),
        };
        if !stems.is_empty() && (owner.is_some() || wanted.contains(name)) {
            let path = folder.join(name);
            if canonical(&path).is_err() || fs::File::open(&path).is_err() {
                unreadable(candidates, &path);
                continue;
            }
        }
        match (owner, stems.first()) {
            (Some((media, kind)), _) => sidecars.entry(media).or_default().push(sidecar(kind)),
            (None, Some((_, kind))) if wanted.contains(name) => {
                let _ = results.send(Message::Orphan(sidecar(kind)));
            }
            (None, _) => {}
        }
    }

    for name in media {
        let path = folder.join(name);
        let Ok(canonical) = canonical(&path) else {
            unreadable(candidates, &path);
            continue;
        };
        if !seen.insert(canonical.clone()) {
            continue;
        }
        let Ok(metadata) = fs::metadata(&path) else {
            unreadable(candidates, &path);
            continue;
        };
        let inside = canonical.starts_with(archive);
        let holder = inside.then(|| held(&canonical)).flatten();
        let unsupported = if sidecar::is_incomplete(name) {
            Some(Unsupported::Incomplete)
        } else if inside && holder.is_none() {
            Some(Unsupported::InsideArchive)
        } else if fs::File::open(&path).is_err() {
            Some(Unsupported::Unreadable)
        } else {
            None
        };
        let candidate = Candidate {
            size: metadata.len(),
            sidecars: sidecars
                .get(sidecar::media_stem(name))
                .cloned()
                .unwrap_or_default(),
            media: path,
            folders: folders.clone(),
            unsupported,
            holder,
        };
        if candidates.send(candidate).is_err() {
            break;
        }
    }
    subfolders
}

fn folder_name(folder: &Path) -> Option<String> {
    folder
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
}
