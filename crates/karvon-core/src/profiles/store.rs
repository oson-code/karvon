use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::{Link, Subscription, Usage};
use crate::{config::Section, engine::files};

/// Why the profiles could not be read or changed.
#[derive(Debug, Error)]
pub enum StoreError {
    #[error("the profiles cannot be read or saved")]
    Io(#[from] io::Error),
    #[error("the list of profiles is damaged")]
    Damaged(#[from] serde_json::Error),
    #[error("this profile no longer exists")]
    Unknown,
}

/// Identifies a profile for as long as it exists; never used again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProfileId(u32);

/// One profile in the user's list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub id: ProfileId,
    pub name: String,
    /// Where updates come from. A profile from a file has none.
    pub link: Option<Link>,
    pub usage: Option<Usage>,
    /// How often the server wants to be asked again, in seconds.
    pub update_interval: Option<u64>,
    /// When it was last downloaded or imported, in seconds since 1970.
    pub updated: u64,
}

impl Profile {
    /// Whether the server's update interval has passed at `now`.
    #[must_use]
    pub fn is_due(&self, now: SystemTime) -> bool {
        let next = self
            .update_interval
            .map(|interval| self.updated.saturating_add(interval));
        self.link.is_some() && next.is_some_and(|next| next <= seconds(now))
    }
}

/// What `profiles.json` holds.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Index {
    next_id: u32,
    active: Option<ProfileId>,
    profiles: Vec<Profile>,
}

/// The user's profiles, kept in one folder: a list, and one YAML file for each.
#[derive(Debug)]
pub struct Profiles {
    dir: PathBuf,
    index: Index,
}

impl Profiles {
    /// Reads the profiles in `dir`, which is created if needed.
    ///
    /// # Errors
    ///
    /// Fails if the folder cannot be used, or if its list is damaged. The list is left as it is
    /// then, so that nothing is lost.
    pub fn open(dir: impl Into<PathBuf>) -> Result<Self, StoreError> {
        let dir = dir.into();
        files::create_private_dir(&dir)?;
        let index = match fs::read_to_string(index_file(&dir)) {
            Ok(text) => serde_json::from_str(&text)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Index::default(),
            Err(error) => return Err(error.into()),
        };
        Ok(Self { dir, index })
    }

    /// Every profile, in the order they were added.
    #[must_use]
    pub fn list(&self) -> &[Profile] {
        &self.index.profiles
    }

    /// The profile in use.
    #[must_use]
    pub fn active(&self) -> Option<&Profile> {
        self.find(self.index.active?).ok()
    }

    /// The YAML of a profile, as it was downloaded.
    ///
    /// # Errors
    ///
    /// Fails if there is no such profile, or if its file cannot be read.
    pub fn text(&self, id: ProfileId) -> Result<String, StoreError> {
        self.find(id)?;
        Ok(fs::read_to_string(self.file(id))?)
    }

    /// The downloaded nodes of a profile's providers, by provider name.
    ///
    /// # Errors
    ///
    /// Fails if there is no such profile, or if its file cannot be read.
    pub fn provider_nodes(
        &self,
        id: ProfileId,
    ) -> Result<BTreeMap<String, Vec<Section>>, StoreError> {
        self.find(id)?;
        match fs::read_to_string(self.nodes_file(id)) {
            Ok(text) => Ok(serde_json::from_str(&text)?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(error) => Err(error.into()),
        }
    }

    /// Adds a subscription. The first profile becomes the active one.
    ///
    /// # Errors
    ///
    /// Fails if the profile cannot be saved.
    pub fn subscribe(
        &mut self,
        link: Link,
        subscription: Subscription,
    ) -> Result<ProfileId, StoreError> {
        let name = subscription.name.clone();
        let name = name.unwrap_or_else(|| link.host().to_owned());
        self.add(name, Some(link), subscription)
    }

    /// Adds a profile from a file or the clipboard, which cannot be updated.
    ///
    /// # Errors
    ///
    /// Fails if the profile cannot be saved.
    pub fn import(
        &mut self,
        name: String,
        subscription: Subscription,
    ) -> Result<ProfileId, StoreError> {
        self.add(name, None, subscription)
    }

    /// Replaces a profile with a newer download. Its name stays, since the user may have chosen it.
    ///
    /// # Errors
    ///
    /// Fails if there is no such profile, or if it cannot be saved.
    pub fn update(&mut self, id: ProfileId, new: Subscription) -> Result<(), StoreError> {
        self.find(id)?;
        self.save(id, &new)?;
        self.change(|index| {
            let profile = find_mut(index, id)?;
            profile.usage = new.usage;
            profile.update_interval = new.update_interval.as_ref().map(Duration::as_secs);
            profile.updated = seconds(SystemTime::now());
            Ok(())
        })
    }

    /// Makes a profile the active one.
    ///
    /// # Errors
    ///
    /// Fails if there is no such profile, or if the list cannot be saved.
    pub fn activate(&mut self, id: ProfileId) -> Result<(), StoreError> {
        self.find(id)?;
        self.change(|index| {
            index.active = Some(id);
            Ok(())
        })
    }

    /// Gives a profile another name.
    ///
    /// # Errors
    ///
    /// Fails if there is no such profile, or if the list cannot be saved.
    pub fn rename(&mut self, id: ProfileId, name: String) -> Result<(), StoreError> {
        self.change(|index| {
            find_mut(index, id)?.name = name;
            Ok(())
        })
    }

    /// Deletes a profile. If it was the active one, none is active afterwards.
    ///
    /// # Errors
    ///
    /// Fails if there is no such profile, or if the list cannot be saved.
    pub fn remove(&mut self, id: ProfileId) -> Result<(), StoreError> {
        self.find(id)?;
        self.change(|index| {
            index.profiles.retain(|profile| profile.id != id);
            index.active = index.active.filter(|active| *active != id);
            Ok(())
        })?;
        for file in [self.file(id), self.nodes_file(id)] {
            match fs::remove_file(file) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
                _ => {}
            }
        }
        Ok(())
    }

    fn add(
        &mut self,
        name: String,
        link: Option<Link>,
        subscription: Subscription,
    ) -> Result<ProfileId, StoreError> {
        let id = ProfileId(self.index.next_id);
        // The file comes first: a list entry without its file would be a broken profile.
        self.save(id, &subscription)?;
        self.change(|index| {
            index.next_id += 1;
            index.active = index.active.or(Some(id));
            index.profiles.push(Profile {
                id,
                name,
                link,
                usage: subscription.usage,
                update_interval: subscription.update_interval.map(|time| time.as_secs()),
                updated: seconds(SystemTime::now()),
            });
            Ok(())
        })?;
        Ok(id)
    }

    /// Changes the list on disk first, so that it never differs from the one in memory.
    fn change(
        &mut self,
        edit: impl FnOnce(&mut Index) -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        let mut index = self.index.clone();
        edit(&mut index)?;
        files::write(
            &index_file(&self.dir),
            &serde_json::to_string_pretty(&index)?,
        )?;
        self.index = index;
        Ok(())
    }

    fn find(&self, id: ProfileId) -> Result<&Profile, StoreError> {
        let mut profiles = self.index.profiles.iter();
        profiles
            .find(|profile| profile.id == id)
            .ok_or(StoreError::Unknown)
    }

    fn save(&self, id: ProfileId, subscription: &Subscription) -> Result<(), StoreError> {
        let nodes = serde_json::to_string(&subscription.provider_nodes)?;
        files::write(&self.nodes_file(id), &nodes)?;
        Ok(files::write(&self.file(id), &subscription.text)?)
    }

    fn file(&self, id: ProfileId) -> PathBuf {
        self.dir.join(format!("{}.yaml", id.0))
    }

    fn nodes_file(&self, id: ProfileId) -> PathBuf {
        self.dir.join(format!("{}.providers.json", id.0))
    }
}

fn find_mut(index: &mut Index, id: ProfileId) -> Result<&mut Profile, StoreError> {
    let mut profiles = index.profiles.iter_mut();
    profiles
        .find(|profile| profile.id == id)
        .ok_or(StoreError::Unknown)
}

fn index_file(dir: &Path) -> PathBuf {
    dir.join("profiles.json")
}

fn seconds(time: SystemTime) -> u64 {
    // A clock before 1970 is wrong anyway.
    time.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
