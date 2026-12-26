use amp_addons::{
    package::*,
    permissions::{PERMISSIONS, TRUST_NOTICE},
};
use amp_engine_sdk::{Engine, OriginKind};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fmt::Write, fs};

fn generate() -> (String, Value) {
    let mut md = String::from("## 2. What your add-on can use\n\n");
    writeln!(md,"{TRUST_NOTICE}\n\nOnly the following calls and events are exposed. List each target in `uses` and request the named permission. An event also needs `events.subscribe:<topic>` for the topic or its engine wildcard.\n").unwrap();
    let mut engines = json!({});
    for m in [
        amp_library::LibraryEngine::default().manifest(),
        amp_player::Player::default().manifest(),
        amp_playlists::Playlists::default().manifest(),
    ] {
        let id = m.id.as_str();
        writeln!(md, "### {id} {} (Lite, Full, Server)\n", m.version).unwrap();
        let mut methods = json!({});
        for spec in m
            .methods
            .into_iter()
            .filter(|s| s.allowed.contains(&OriginKind::Addon))
            .filter(|s| {
                !matches!(
                    s.name.as_str(),
                    "stem_source" | "register_stems" | "dj_audio"
                )
            })
        {
            let permission = spec.permission.expect("Missing permission");
            let doc = spec.addon_doc.expect("Missing schema");
            let name = spec.name;
            writeln!(
                md,
                "#### `{id}.{name}` - `{permission}` - {} ms\n\n```json\n{}\n```\n",
                spec.timeout_ms,
                serde_json::to_string_pretty(&doc).unwrap()
            )
            .unwrap();
            methods[&name] =
                json!({"permission":permission,"timeout_ms":spec.timeout_ms,"doc":doc});
        }
        let mut events = json!({});
        for (topic, permission) in m.topic_permissions {
            let name = topic.strip_prefix(&format!("{id}.")).unwrap();
            let doc = &methods[name]["doc"];
            assert!(doc["reply"].is_object(), "Missing event schema for {topic}");
            events[&topic] =
                json!({"permission":permission,"data":doc["reply"],"example":doc["reply_example"]});
            writeln!(md,"Event `{topic}` needs `{permission}`. Its data matches the `{id}.{name}` reply above.\n").unwrap();
        }
        engines[id] = json!({"version":m.version,"builds":["lite","full","server"],"methods":methods,"events":events});
    }
    md.push_str("### Permission catalog\n\nPermission names alone do not make a feature available. Screen rendering, file, display, streaming and media brokers are pending.\n\n| Permission | Scope | User sees |\n|---|---|---|\n");
    for p in PERMISSIONS {
        writeln!(
            md,
            "| `{}` | {} | {} |",
            p.name,
            p.allows.replace('<', "&lt;"),
            p.label.replace('<', "&lt;")
        )
        .unwrap();
    }
    let sources: Vec<_> = SKIN_TOKENS.lines().collect();
    writeln!(
        md,
        "\n### Allowed skin token sources\n\n{}",
        sources.join(", ")
    )
    .unwrap();
    let tokens: BTreeSet<_> = include_str!("../../../ui/kit/src/tokens.css")
        .lines()
        .filter_map(|s| s.trim().split_once(':').map(|(name, _)| name.trim()))
        .filter(|s| s.starts_with("--amp-"))
        .collect();
    writeln!(md,"\n### Theme variables\n\n{}\n\n## 3. Limits\n\nAPI {API}. Newer versions are refused. Platforms are {}. Store persistent data in `AMP_ADDON_DATA`. Use the per-method deadlines above. Allow 5 seconds for hello and 2 seconds for stop.\n\n| Limit | Maximum |\n|---|---:|",tokens.iter().copied().collect::<Vec<_>>().join(", "),PLATFORMS.join(", ")).unwrap();
    let limits = json!({"package_bytes":MAX_PACKAGE,"entries":MAX_ENTRIES,"manifest_bytes":MAX_MANIFEST,"message_bytes":amp_addon_runtime::MAX_MESSAGE,"state_bytes":4194304,"ui_nodes":1024,"ui_levels":24,"requests_per_second":50,"burst":200,"default_timeout_ms":5000,"subscriptions":256});
    for (key, value) in limits.as_object().unwrap() {
        writeln!(md, "| {key} | {value} |").unwrap();
    }
    (
        md,
        json!({"api":API,"platforms":PLATFORMS,"limits":limits,"engines":engines,"permissions":PERMISSIONS,"theme_variables":tokens,"skin_token_sources":sources,"trust":TRUST_NOTICE}),
    )
}

pub fn write() -> Result<(), String> {
    let (md, caps) = generate();
    let source = include_str!("guide.md").replace("\r\n", "\n");
    fs::write("ADDON_BUILDER.md", source.replace("<!-- access -->", &md))
        .map_err(|_| "Cannot write builder guide")?;
    fs::write("addon-capabilities.json", format!("{caps:#}\n"))
        .map_err(|_| "Cannot write capability list".into())
}

#[test]
fn guide_only_lists_public_methods() {
    let (md, caps) = generate();
    assert!(md.contains("library.stats"));
    assert_eq!(
        caps["engines"]["playlists"]["methods"]["list"]["permission"],
        "playlists.read"
    );
    assert!(caps["engines"]["playlists"]["methods"]["play"].is_null());
    assert!(caps["engines"]["player"]["methods"]["set_output"].is_null());
    assert_eq!(
        caps["engines"]["player"]["events"]["player.position"]["permission"],
        "player.read"
    );
    for topic in ["player.preview", "player.output_changed"] {
        assert!(caps["engines"]["player"]["events"][topic].is_null());
    }
    assert!(md.contains("--amp-bg-deep"));
}
