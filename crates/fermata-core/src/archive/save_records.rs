use super::*;
use std::collections::BTreeMap;

impl Archive {
    /// Each payload must be named by the post. Already published images need no payload.
    pub fn save_post(
        &mut self,
        owner: ChannelId,
        post: &Post,
        payloads: &[&[u8]],
        workspace: &mut Workspace,
    ) -> Result<Saved> {
        self.verify_root()?;
        let id = post.id();
        let current = self.catalog.posts.get(&id);
        if self.catalog.unresolved_posts.contains(&id)
            || current.is_some_and(|e| e.owner != owner)
            || self
                .catalog
                .post_by_source(post.source())
                .is_some_and(|other| other != id)
        {
            return Err(Error::PostConflict(id));
        }
        let channel = self
            .catalog
            .channels
            .get(&owner)
            .ok_or(Error::UnknownChannel(owner))?;
        let parent = self.root.join(&channel.folder);
        if read_record::<Channel>(&parent, owner)?.is_none() {
            return Err(Error::Changed(parent));
        }
        let folder = current.map_or_else(
            || format!("{}/posts/{id}", channel.folder),
            |e| e.folder.clone(),
        );
        let dir = self.root.join(&folder);
        let mut record = post.clone();
        let previous = read_record::<Post>(&dir, id)?;
        let edited = if let Some(entry) = current {
            let old = &entry.record;
            if old.source() != post.source() || old.observed > post.observed {
                return Err(Error::PostConflict(id));
            }
            record.merge(old)
        } else {
            false
        };
        let disk = previous.as_ref().map(|(_, p)| p);
        let published = disk == Some(&record);
        if !published && disk != current.map(|e| &e.record) {
            return Err(Error::Changed(dir));
        }
        record.validate().map_err(|source| Error::InvalidRecord {
            path: dir.join(Post::FILE),
            source,
        })?;
        ensure_dir(&parent.join("posts"))?;
        ensure_dir(&dir)?;
        self.reached(Step::Folder)?;
        self.save_images(&dir, &record, payloads, current)?;
        if !published {
            let revision = previous.filter(|_| edited).map(|(bytes, _)| bytes);
            self.publish_record(&dir, &record, revision)?;
        }
        let mut history = current
            .map(|entry| entry.history.clone())
            .unwrap_or_default();
        if edited && let Some(entry) = current {
            history.push(entry.record.clone());
        }
        let missing = current
            .into_iter()
            .flat_map(|e| &e.missing)
            .filter(|name| !dir.join(name).is_file())
            .cloned()
            .collect();
        let entry = PostEntry {
            owner,
            folder,
            record,
            history,
            missing,
        };
        self.catalog.post_sources.insert(post.source().clone(), id);
        self.catalog.posts.insert(id, entry);
        Ok(self.index(workspace, |w, a| w.save_post(a.id, &a.catalog.posts[&id])))
    }

    fn save_images(
        &self,
        dir: &Path,
        post: &Post,
        payloads: &[&[u8]],
        current: Option<&PostEntry>,
    ) -> Result<()> {
        let listed = post.files();
        let mut pending = BTreeMap::new();
        for &bytes in payloads {
            let name = image_name(bytes);
            if !listed.contains(name.as_str())
                || pending
                    .insert(name.clone(), bytes)
                    .is_some_and(|old| old != bytes)
            {
                return Err(Error::Changed(dir.join(name)));
            }
        }
        for name in listed {
            let target = dir.join(name);
            if target.is_file() {
                if let Some(bytes) = pending.remove(name)
                    && fs::read(&target).at(&target)? != bytes
                {
                    return Err(Error::Changed(target));
                }
            } else if !pending.contains_key(name)
                && !current.is_some_and(|e| e.missing.iter().any(|file| file == name))
            {
                return Err(Error::Changed(target));
            }
        }
        for (i, (name, bytes)) in pending.into_iter().enumerate() {
            let staging = self.root.join(STAGING);
            ensure_dir(&staging)?;
            let tmp = format!("{}-{name}", Uuid::new_v4());
            let _hold = self.holds.hold(vec![tmp.clone()]);
            let path = staging.join(tmp);
            let result = write_synced(&path, bytes).and_then(|()| {
                self.reached(Step::ImageStaged(i))?;
                publish_staged(&path, &dir.join(name))
            });
            if let Err(error) = result {
                let _ = fs::remove_file(&path);
                return Err(error);
            }
            self.reached(Step::Image(i))?;
        }
        Ok(())
    }

    pub fn save_playlist(&mut self, record: &Playlist, workspace: &mut Workspace) -> Result<Saved> {
        self.verify_root()?;
        let id = record.id();
        let current = self.catalog.playlists.get(&id);
        if self.catalog.unresolved_playlists.contains(&id)
            || self
                .catalog
                .playlist_by_source(record.source())
                .is_some_and(|other| other != id)
        {
            return Err(Error::PlaylistConflict(id));
        }
        let folder = match current {
            Some(entry) => entry.folder.clone(),
            None => self.owner_folder::<Playlist>("playlists", &record.name, id)?,
        };
        let dir = self.root.join(&folder);
        record.validate().map_err(|source| Error::InvalidRecord {
            path: dir.join(Playlist::FILE),
            source,
        })?;
        let old = read_record::<Playlist>(&dir, id)?;
        let disk = old.as_ref().map(|(_, r)| r);
        if disk != Some(record) && disk != current.map(|e| &e.record) {
            return Err(Error::Changed(dir));
        }
        if current.is_some_and(|e| {
            e.record.source() != record.source() || e.record.observed() > record.observed()
        }) {
            return Err(Error::PlaylistConflict(id));
        }
        ensure_dir(&self.root.join("playlists"))?;
        ensure_dir(&dir)?;
        self.reached(Step::Folder)?;
        if disk != Some(record) {
            self.publish_record(&dir, record, None)?;
        }
        self.catalog
            .playlist_sources
            .insert(record.source().clone(), id);
        self.catalog.playlists.insert(
            id,
            PlaylistEntry {
                folder,
                record: record.clone(),
            },
        );
        Ok(self.index(workspace, |w, a| {
            w.save_playlist(a.id, &a.catalog.playlists[&id])
        }))
    }
}
