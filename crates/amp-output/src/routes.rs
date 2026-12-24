//! Pure routing policy. A saved preference is never replaced by a fallback.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Devices {
    pub named: Vec<(String, String)>,
    pub headphones: Vec<String>,
    pub system: Option<String>,
    pub generation: u64,
}

impl Devices {
    pub fn ids(&self) -> Vec<String> {
        self.named.iter().map(|(id, _)| id.clone()).collect()
    }
    pub fn route<'a>(&'a self, preference: &'a str) -> &'a str {
        self.named
            .iter()
            .find(|(id, _)| id == preference)
            .or_else(|| self.named.iter().find(|(_, name)| name == preference))
            .map_or("default", |(id, _)| id)
    }

    pub fn reason(from: &str, to: &str) -> &'static str {
        if from != "default" && to == "default" {
            "disconnected"
        } else if from == "default" && to != "default" {
            "reconnected"
        } else {
            "automatic"
        }
    }
}

pub fn device_key(id: &str, first: usize, channels: u16) -> String {
    if channels >= 4 {
        format!("{id}#{}", first / 2 + 1)
    } else if matches!(id, "default" | "null") {
        format!("device:{id}")
    } else {
        id.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pin_survives_unplug_and_reconnect() {
        let mut devices = Devices::default();
        let pin = "17";
        devices.named.push(("17".into(), "USB".into()));
        assert_eq!(devices.route(pin), "17");
        devices.named.clear();
        assert_eq!(devices.route(pin), "default");
        assert_eq!(Devices::reason(pin, devices.route(pin)), "disconnected");
        devices.named.push(("17".into(), "USB".into()));
        assert_eq!(devices.route(pin), "17");
        assert_eq!(
            Devices::reason("default", devices.route(pin)),
            "reconnected"
        );
        assert_eq!(devices.route("USB"), "17");
        assert_eq!(devices.route("default"), "default");
    }
    #[test]
    fn backend_ids_dont_alias_null_or_channel_pairs() {
        assert_ne!(device_key("null", 0, 2), "null");
        assert_ne!(device_key("default", 0, 2), "default");
        assert_eq!(device_key("12", 0, 2), "12");
        assert_ne!(device_key("12", 0, 4), device_key("12", 2, 4));
    }
}
