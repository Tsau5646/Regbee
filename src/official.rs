//! Profiles shipped with Regbee (folder `profiles/`). Only these are used to recognize a device:
//! a profile made by a user may be wrong or partial.

use crate::profile::Profile;

/// One `include_str!("../profiles/<file>.regbee-profile.json")` per official profile.
/// None yet: a profile only comes in with a manufacturer document behind its addresses.
const FILES: &[&str] = &[];

pub fn profiles() -> Vec<Profile> {
    FILES.iter().filter_map(|t| Profile::parse(t).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shipped_profile_is_valid_and_sourced() {
        for t in FILES {
            let p = Profile::parse(t).unwrap();
            assert!(!p.source.trim().is_empty(), "{}: where do the addresses come from?", p.name);
        }
    }
}
