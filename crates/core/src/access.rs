//! Volatile PC-access profiles. A lease is not a filesystem or process sandbox.
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile { Folder, Supervised, Full }
impl Profile {
    pub fn name(self) -> &'static str { match self { Self::Folder => "folder", Self::Supervised => "supervised", Self::Full => "full" } }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule { Deny, Ask, Auto }
impl Rule { pub fn name(self) -> &'static str { match self { Self::Deny => "deny", Self::Ask => "ask", Self::Auto => "auto" } } }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capability { Execute, Files, Observe, Input }
impl Capability {
    pub const ALL: [Self; 4] = [Self::Execute, Self::Files, Self::Observe, Self::Input];
    pub fn name(self) -> &'static str { match self { Self::Execute => "exec", Self::Files => "files", Self::Observe => "observe", Self::Input => "input" } }
    fn index(self) -> usize { match self { Self::Execute => 0, Self::Files => 1, Self::Observe => 2, Self::Input => 3 } }
}
#[derive(Clone, Debug)]
pub struct Grant {
    pub profile: Profile,
    pub rules: [Rule; 4],
    pub seconds: u64,
    pub elevated: bool,
}
impl Grant {
    pub fn full(seconds: u64, elevated: bool) -> Result<Self, &'static str> {
        let grant = Self { profile: Profile::Full, rules: [Rule::Auto; 4], seconds, elevated };
        grant.validate()?; Ok(grant)
    }
    pub fn supervised(seconds: u64, rules: &str, elevated: bool) -> Result<Self, &'static str> {
        let mut grant = Self { profile: Profile::Supervised, rules: [Rule::Deny; 4], seconds, elevated };
        for item in rules.split(',') {
            let (name, mode) = item.split_once('=').unwrap_or((item, "ask"));
            let cap = Capability::ALL.into_iter().find(|c| c.name() == name).ok_or("capacité inconnue : exec,files,observe,input")?;
            let rule = match mode { "ask" => Rule::Ask, "auto" => Rule::Auto, "deny" => Rule::Deny, _ => return Err("règle inconnue : ask,auto,deny") };
            grant.rules[cap.index()] = rule;
        }
        grant.validate()?; Ok(grant)
    }
    pub fn rule(&self, capability: Capability) -> Rule { self.rules[capability.index()] }
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.profile == Profile::Folder || !(1..=14_400).contains(&self.seconds) { return Err("durée requise : 1 seconde à 4 heures"); }
        Ok(())
    }
}
#[derive(Clone, Debug)]
pub struct Lease { pub grant: Grant, pub deadline: Instant }
impl Lease {
    pub fn new(grant: Grant, now: Instant) -> Result<Self, &'static str> {
        grant.validate()?;
        Ok(Self { deadline: now + Duration::from_secs(grant.seconds), grant })
    }
    pub fn remaining(&self, now: Instant) -> Duration { self.deadline.saturating_duration_since(now) }
    pub fn active(&self, now: Instant) -> bool { now < self.deadline }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_is_explicit_auto_and_expires_at_the_boundary() {
        let now = Instant::now();
        let lease = Lease::new(Grant::full(60, false).unwrap(), now).unwrap();
        assert!(lease.active(now));
        assert!(!lease.active(now + Duration::from_secs(60)));
        for cap in Capability::ALL { assert_eq!(lease.grant.rule(cap), Rule::Auto); }
        assert!(Grant::full(0, false).is_err());
        assert!(Grant::full(14_401, false).is_err());
    }
    #[test]
    fn supervised_rules_are_independent_and_unknown_options_fail() {
        let grant = Grant::supervised(60, "exec,files=deny,observe=auto", false).unwrap();
        assert_eq!(grant.rule(Capability::Execute), Rule::Ask);
        assert_eq!(grant.rule(Capability::Files), Rule::Deny);
        assert_eq!(grant.rule(Capability::Observe), Rule::Auto);
        assert_eq!(grant.rule(Capability::Input), Rule::Deny);
        assert!(Grant::supervised(60, "secret=auto", false).is_err());
        assert!(Grant::supervised(60, "exec=typo", false).is_err());
    }
}
