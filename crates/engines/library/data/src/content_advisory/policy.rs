//! User-facing policy is a view over the existing portable filters, not a second setting.
use crate::smart_filters::{Field, Filter};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
    Any,
    AvoidExplicit,
    CleanOnly,
}
impl Policy {
    pub const ALL: [Self; 3] = [Self::Any, Self::AvoidExplicit, Self::CleanOnly];
    /// Explicit shortcuts only. Opening an editor never changes existing rules.
    pub const PRESETS: [(&'static str, Self); 6] = [
        ("Meeting", Self::AvoidExplicit),
        ("Walk-In", Self::AvoidExplicit),
        ("Recognition", Self::AvoidExplicit),
        ("Background", Self::AvoidExplicit),
        ("Everyday", Self::AvoidExplicit),
        ("Party", Self::Any),
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Any => "Any",
            Self::AvoidExplicit => "Avoid explicit (allow unknown)",
            Self::CleanOnly => "Clean only (known clean)",
        }
    }
    /// Unsupported/negative/custom combinations remain custom until an explicit choice.
    pub fn selected(filters: &[Filter]) -> Option<Self> {
        let mut any = false;
        let mut clean = false;
        for filter in filters
            .iter()
            .filter(|f| matches!(f.field(), Field::Clean | Field::AvoidExplicit))
        {
            any = true;
            match filter {
                Filter::Flag {
                    field: Field::Clean,
                    value: true,
                } => clean = true,
                Filter::Flag {
                    field: Field::AvoidExplicit,
                    value: true,
                } => {}
                _ => return None,
            }
        }
        Some(if !any {
            Self::Any
        } else if clean {
            Self::CleanOnly
        } else {
            Self::AvoidExplicit
        })
    }
    pub fn apply(self, filters: &mut Vec<Filter>) {
        filters.retain(|f| !matches!(f.field(), Field::Clean | Field::AvoidExplicit));
        match self {
            Self::Any => {}
            Self::AvoidExplicit => filters.push(Filter::new(Field::AvoidExplicit)),
            Self::CleanOnly => filters.push(Filter::new(Field::Clean)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Preparation, Track,
        content_advisory::{Classification, set_manual},
        show::Settings,
    };
    #[test]
    fn content_presets_match_the_android_portable_contract() {
        let contract: serde_json::Value =
            serde_json::from_str(include_str!("../../tests/fixtures/content_presets.json"))
                .unwrap();
        assert_eq!(contract.as_array().unwrap().len(), Policy::PRESETS.len());
        for ((name, policy), expected) in Policy::PRESETS
            .into_iter()
            .zip(contract.as_array().unwrap())
        {
            let mut filters = Vec::new();
            policy.apply(&mut filters);
            assert_eq!(expected["name"], name);
            assert_eq!(expected["filters"], serde_json::to_value(filters).unwrap());
        }
    }
    #[test]
    fn policies_preserve_unknown_distinction_and_unrelated_rules() {
        let mut filters = vec![Filter::new(Field::Bpm)];
        for (policy, allowed) in [
            (Policy::Any, [true, true, true]),
            (Policy::AvoidExplicit, [true, false, true]),
            (Policy::CleanOnly, [true, false, false]),
        ] {
            policy.apply(&mut filters);
            assert_eq!(Policy::selected(&filters), Some(policy));
            assert_eq!(filters[0].field(), Field::Bpm);
            for (classification, expected) in [
                Classification::Clean,
                Classification::Explicit,
                Classification::Unknown,
            ]
            .into_iter()
            .zip(allowed)
            {
                let mut preparation = Preparation::default();
                set_manual(&mut preparation, classification);
                preparation.bpm = Some(128.);
                let track = Track {
                    path: "song.mp3".into(),
                    title: "Song".into(),
                    preparation,
                };
                let mut profile = Settings::default().playlists.remove(0);
                profile.filters = filters.clone();
                assert_eq!(profile.allows_content(&track), expected);
                assert_eq!(crate::show::eligible(&profile, &track), expected);
            }
        }
        filters.push(Filter::Flag {
            field: Field::Clean,
            value: false,
        });
        assert_eq!(Policy::selected(&filters), None);
    }
    #[test]
    fn avoid_explicit_is_versioned_before_sync_or_export() {
        let root = tempfile::tempdir().unwrap();
        let mut settings = Settings::default();
        assert_eq!(settings.required_version(), 1);
        Policy::AvoidExplicit.apply(&mut settings.playlists[0].filters);
        assert_eq!(settings.required_version(), 5);
        assert!(settings.validate().is_err());
        settings.save(root.path()).unwrap();
        let loaded = Settings::load(root.path()).unwrap();
        assert_eq!(loaded.version, 5);
        let bytes =
            crate::show::SmartPlaylistExport::encode(&loaded.playlists[0], root.path()).unwrap();
        let mut package: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(package["version"], 6);
        package["version"] = serde_json::json!(5);
        assert!(
            crate::show::SmartPlaylistExport::decode(
                &serde_json::to_vec(&package).unwrap(),
                root.path()
            )
            .is_err()
        );
        let rules = &loaded.playlists[0];
        let mut operation = crate::playlist_sync_contract::Operation {
            protocol: 1,
            operation_id: "policy-op".into(),
            device_id: "device".into(),
            server_id: "server".into(),
            library_id: "library".into(),
            document_id: format!("smart_{}", rules.id),
            kind: crate::playlist_sync_contract::Kind::Smart,
            document_version: 5,
            action: crate::playlist_sync_contract::Action::Create,
            creation_visibility: None,
            base_revision: None,
            document: Some(serde_json::to_value(rules).unwrap()),
        };
        operation.validate("server", "library").unwrap();
        operation.document_version = 4;
        assert!(operation.validate("server", "library").is_err());
    }
}
