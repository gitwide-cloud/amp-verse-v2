use super::*;
use semver::{Version, VersionReq};
use std::collections::BTreeSet;

pub struct AddonAccess {
    pub uses: BTreeMap<EngineId, VersionReq>,
    pub requested: BTreeSet<String>,
    pub grants: BTreeSet<String>,
}

pub(super) struct Access {
    pub policy: AddonAccess,
    last: Instant,
    credit: Duration,
}

const BURST: Duration = Duration::from_secs(4);
const COST: Duration = Duration::from_millis(20);

impl Access {
    pub fn new(policy: AddonAccess) -> Self {
        Self {
            policy,
            last: Instant::now(),
            credit: BURST,
        }
    }
    fn charge(&mut self, now: Instant) -> bool {
        self.credit = self
            .credit
            .saturating_add(now.saturating_duration_since(self.last))
            .min(BURST);
        self.last = now;
        let Some(left) = self.credit.checked_sub(COST) else {
            return false;
        };
        self.credit = left;
        true
    }
}

fn denied(permission: &str) -> Outcome {
    Outcome::error(
        ErrorCode::Denied,
        format!("This add-on doesn't have permission: {permission}"),
    )
}

pub(super) fn authorize(
    reg: &mut BTreeMap<EngineId, Entry>,
    id: &EngineId,
    req: &Request,
) -> Result<(), Outcome> {
    let Some(caller) = reg
        .get_mut(id)
        .filter(|e| e.state == "running" && e.removal.as_ref().is_some_and(|s| !*s.borrow()))
    else {
        return Err(denied("inactive add-on"));
    };
    let access = caller
        .access
        .as_mut()
        .ok_or_else(|| denied("inactive add-on"))?;
    if !access.charge(Instant::now()) {
        return Err(Outcome::error(
            ErrorCode::RateLimited,
            "Too many add-on requests.",
        ));
    }
    let policy = &reg[id].access.as_ref().unwrap().policy;
    let range = policy
        .uses
        .get(&req.engine)
        .ok_or_else(|| denied(req.engine.as_str()))?;
    let Some(target) = reg.get(&req.engine) else {
        return Ok(());
    };
    let spec = target
        .manifest
        .methods
        .iter()
        .find(|m| m.name == req.method)
        .ok_or_else(|| denied("unlisted method"))?;
    let permission = spec
        .permission
        .as_deref()
        .filter(|p| !p.is_empty())
        .ok_or_else(|| denied(&spec.name))?;
    if !spec.allowed.contains(&OriginKind::Addon)
        || spec.addon_doc.is_none()
        || !policy.grants.contains(permission)
    {
        return Err(denied(permission));
    }
    if compatible(range, &target.manifest.version) {
        Ok(())
    } else {
        Err(denied("engine version"))
    }
}

pub fn compatible(range: &VersionReq, version: &str) -> bool {
    let Ok(mut version) = Version::parse(version) else {
        return false;
    };
    if range.matches(&version) {
        return true;
    }
    // Broad API ranges such as >=1 also cover the matching AMP alpha builds.
    version.pre = semver::Prerelease::EMPTY;
    range.comparators.iter().all(|c| c.pre.is_empty()) && range.matches(&version)
}

impl Core {
    /// Recheck at delivery so revocation also applies to existing subscriptions.
    pub fn addon_event_allowed(&self, id: &EngineId, event: &Announcement) -> bool {
        let reg = self.0.registry.lock().unwrap();
        let Some(access) = reg
            .get(id)
            .filter(|e| e.state == "running" && e.removal.as_ref().is_some_and(|s| !*s.borrow()))
            .and_then(|e| e.access.as_ref())
        else {
            return false;
        };
        let policy = &access.policy;
        let Some(target) = reg.get(&event.engine) else {
            return false;
        };
        let manifest = &target.manifest;
        let Some(permission) = manifest.topic_permissions.get(&event.topic) else {
            return false;
        };
        manifest.topics.contains(&event.topic)
            && policy
                .uses
                .get(&event.engine)
                .is_some_and(|range| compatible(range, &manifest.version))
            && policy.grants.contains(permission)
            && (policy
                .grants
                .contains(&format!("events.subscribe:{}", event.topic))
                || policy
                    .grants
                    .contains(&format!("events.subscribe:{}.*", event.engine)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn burst_and_refill() {
        let mut access = Access::new(AddonAccess {
            uses: BTreeMap::new(),
            requested: BTreeSet::new(),
            grants: BTreeSet::new(),
        });
        let now = access.last;
        for _ in 0..200 {
            assert!(access.charge(now));
        }
        assert!(!access.charge(now + Duration::from_millis(19)));
        assert!(access.charge(now + COST));
        assert!(!access.charge(now + COST));
        for _ in 0..50 {
            assert!(access.charge(now + COST + Duration::from_secs(1)));
        }
        assert!(!access.charge(now + COST + Duration::from_secs(1)));
    }
}
