//! Device settings on the card, `/.kinda/device.json`: the frontlight now,
//! and power and the lock screen later. Kept apart from `state.json`, which
//! the reader writes on every book change.

use serde::{Deserialize, Serialize};

use crate::{
    light::Light,
    storage::{Storage, StorageError},
};

const PATH: &str = "/.kinda/device.json";

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Device {
    #[serde(default)]
    pub light: Light,
}

impl Device {
    /// The settings, for changing and writing back: a missing or damaged file
    /// gives the defaults, but a card error is an error, so a flaky read
    /// can't lead to writing defaults over the real file.
    pub fn load(storage: &mut impl Storage) -> Result<Self, StorageError> {
        match storage.read(PATH) {
            Ok(data) => Ok(serde_json::from_slice::<Device>(&data).unwrap_or_default().clamped()),
            Err(StorageError::NotFound) => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    pub fn save(&self, storage: &mut impl Storage) -> Result<(), StorageError> {
        let json = serde_json::to_vec(self).map_err(|_| StorageError::Io)?;
        storage.write(PATH, &json)
    }

    fn clamped(self) -> Self {
        Self { light: self.light.clamped() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::MemStorage;

    #[test]
    fn saves_and_loads_the_light() {
        let mut storage = MemStorage::default();
        assert_eq!(Device::load(&mut storage), Ok(Device::default()));
        let device = Device { light: Light { on: true, brightness: 70, warmth: 10 } };
        device.save(&mut storage).unwrap();
        assert_eq!(Device::load(&mut storage), Ok(device));
    }

    #[test]
    fn a_damaged_file_gives_defaults_and_odd_values_are_clamped() {
        let mut storage = MemStorage::with(&[(PATH, b"{not json")]);
        assert_eq!(Device::load(&mut storage), Ok(Device::default()));
        let mut storage = MemStorage::with(&[(PATH, br#"{"light":{"on":true,"brightness":0,"warmth":180}}"#)]);
        assert_eq!(Device::load(&mut storage).unwrap().light, Light { on: true, brightness: 1, warmth: 100 });
    }
}
