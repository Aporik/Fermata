//! The profile photos of the account's channels, kept in memory only while the account stays.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use fermata_core::youtube::account::Channel;

use crate::media::lock;

/// One account's photos as `data:` URLs, by address.
#[derive(Default)]
pub struct Photos(Mutex<HashMap<String, String>>);

impl Photos {
    /// The photo of each channel, with those not kept yet read by `fetch`. `None` where a channel
    /// has none or it could not be fetched.
    pub fn of(
        &self,
        channels: &[Channel],
        fetch: impl FnOnce(&[&str]) -> Vec<Option<String>>,
    ) -> Vec<Option<String>> {
        let missing: Vec<&str> = {
            let kept = lock(&self.0);
            (channels.iter())
                .filter_map(|channel| channel.photo.as_deref())
                .filter(|url| !kept.contains_key(*url))
                .collect()
        };
        let fetched = fetch(&missing);
        let mut kept = lock(&self.0);
        kept.extend(
            (missing.into_iter().zip(fetched))
                .filter_map(|(url, photo)| Some((url.to_owned(), photo?))),
        );
        (channels.iter())
            .map(|channel| kept.get(channel.photo.as_deref()?).cloned())
            .collect()
    }
}

/// The photos of the current account. Each account gets its own [`Photos`], so a fetch that
/// outlasts its account never adds to the next one's.
#[derive(Default)]
pub struct Current(Mutex<Arc<Photos>>);

impl Current {
    /// Take it before listing the channels, so it is no newer than their account.
    pub fn get(&self) -> Arc<Photos> {
        Arc::clone(&lock(&self.0))
    }

    /// The account changed.
    pub fn renew(&self) {
        *lock(&self.0) = Arc::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel(photo: &str) -> Channel {
        Channel {
            name: "One".into(),
            handle: None,
            photo: Some(photo.into()),
            page_id: None,
            data_sync_id: None,
            switch_path: None,
            selected: true,
        }
    }

    fn fetched(urls: &[&str]) -> Vec<Option<String>> {
        urls.iter().map(|url| Some(format!("data:{url}"))).collect()
    }

    #[test]
    fn a_photo_is_fetched_once_until_the_account_changes() {
        let current = Current::default();
        let channels = [channel("one")];
        let shown = [Some("data:one".to_owned())];
        assert_eq!(current.get().of(&channels, fetched), shown);
        let kept = current.get().of(&channels, |urls| {
            assert!(urls.is_empty());
            Vec::new()
        });
        assert_eq!(kept, shown);
        current.renew();
        assert_eq!(current.get().of(&channels, |_| vec![None]), [None]);
    }

    #[test]
    fn a_fetch_that_outlasts_its_account_leaves_nothing_behind() {
        let current = Current::default();
        let channels = [channel("one")];
        current.get().of(&channels, |urls| {
            current.renew();
            fetched(urls)
        });
        assert_eq!(current.get().of(&channels, |_| vec![None]), [None]);
    }
}
