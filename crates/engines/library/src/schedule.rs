use super::*;
use chrono::{Local, NaiveDateTime, Timelike};

fn time(settings: &Value) -> &str {
    settings["scan_time"].as_str().unwrap_or("03:00")
}

fn due(settings: &Value, now: NaiveDateTime) -> bool {
    settings["scan_enabled"] != false
        && time(settings) == format!("{:02}:{:02}", now.hour(), now.minute())
        && settings["scan_day"] != now.date().to_string()
}

impl LibraryEngine {
    pub(super) fn start_schedule(&mut self, ctx: &Ctx) {
        if cfg!(target_os = "android") {
            return;
        }
        let ctx = ctx.clone();
        self.book_listener.spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(25)).await;
                if due(&ctx.settings().get(), Local::now().naive_local())
                    && matches!(
                        ctx.ask("server", "library_host", json!({})).await,
                        Outcome::Ok(Value::Bool(true))
                    )
                {
                    ctx.ask("library", "scheduled_scan", json!({})).await;
                }
            }
        });
    }

    pub(super) fn scheduled_scan(
        &mut self,
        ctx: &Ctx,
        now: NaiveDateTime,
    ) -> Result<Value, ApiError> {
        let mut settings = ctx.settings().get();
        if self.folders.is_empty()
            || self.scans.running()
            || self.guard_sort().is_err()
            || !due(&settings, now)
        {
            return Ok(Value::Null);
        }
        settings["scan_day"] = json!(now.date().to_string());
        ctx.settings().set(settings)?;
        Ok(self.enqueue(self.folders.keys().cloned().collect(), ctx))
    }

    pub(super) async fn scan_schedule(ctx: &Ctx, update: Option<Value>) -> Result<Value, ApiError> {
        if !matches!(
            ctx.ask("server", "library_host", json!({})).await,
            Outcome::Ok(Value::Bool(true))
        ) {
            return Err(ApiError::new(
                ErrorCode::Denied,
                "Only the hosting server can schedule scans.",
            ));
        }
        let mut settings = ctx.settings().get();
        if let Some(p) = update {
            let minute = p["time"].as_str().ok_or_else(bad)?;
            let parsed = chrono::NaiveTime::parse_from_str(minute, "%H:%M").map_err(|_| bad())?;
            if parsed.format("%H:%M").to_string() != minute {
                return Err(bad());
            }
            settings["scan_time"] = json!(minute);
            settings["scan_enabled"] = json!(p["enabled"].as_bool().ok_or_else(bad)?);
            if let Some(auto) = p["analyze_new"].as_bool() {
                settings["analyse_new_songs"] = json!(if auto { "auto" } else { "manual" });
            }
            ctx.settings().set(settings.clone())?;
        }
        Ok(
            json!({"enabled":settings["scan_enabled"]!=false,"time":time(&settings),"last_day":settings["scan_day"],"analyze_new":settings["analyse_new_songs"].as_str().is_none_or(|m|m=="auto")}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_local_minute_per_day_even_if_clock_repeats() {
        let at = "2026-12-26T03:00:59".parse().unwrap();
        assert!(due(&json!({}), at));
        assert!(!due(&json!({"scan_day":"2026-12-26"}), at));
        assert!(!due(&json!({"scan_enabled":false}), at));
        assert!(!due(&json!({"scan_time":"04:30"}), at));
        assert!(due(
            &json!({"scan_time":"04:30","scan_day":"2026-12-25"}),
            "2026-12-26T04:30:05".parse().unwrap()
        ));
    }
}
