//! Resource limits, and the translation from our configuration into what the operating system is told.
//!
//! The translation is deliberately portable and unit tested, because it is the part that is easy to get subtly
//! wrong and impossible to eyeball in a C header. The call that applies it is one function in `sys::windows`.

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct JobLimits {
    /// Hard ceiling on one process.
    pub memory_bytes: Option<u64>,
    /// Whole job ceiling, which is what stops a tool forking its way around a per process cap.
    pub job_memory_bytes: Option<u64>,
    /// One hundred means no restriction. Anything lower is a share of the processor.
    pub cpu_percent: Option<u32>,
    pub active_processes: Option<u32>,
    /// Enforced by the app rather than the system, because a job object has no wall clock limit.
    pub wall_clock_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LimitError(pub &'static str);

impl LimitError {
    pub fn message(&self) -> &'static str {
        self.0
    }
}

const MINIMUM_MEMORY: u64 = 1 << 20;

impl JobLimits {
    pub fn validate(&self) -> Result<(), LimitError> {
        if let Some(m) = self.memory_bytes {
            if m < MINIMUM_MEMORY {
                return Err(LimitError("the memory limit is below the one megabyte floor"));
            }
        }
        if let Some(m) = self.job_memory_bytes {
            if m < MINIMUM_MEMORY {
                return Err(LimitError("the job memory limit is below the one megabyte floor"));
            }
        }
        if let (Some(job), Some(single)) = (self.job_memory_bytes, self.memory_bytes) {
            if job < single {
                return Err(LimitError("the job memory limit is below the per process limit"));
            }
        }
        if let Some(p) = self.cpu_percent {
            if p == 0 || p > 100 {
                return Err(LimitError("the processor share must be between one and one hundred"));
            }
        }
        if let Some(n) = self.active_processes {
            if n == 0 {
                return Err(LimitError("the process limit cannot be zero"));
            }
        }
        Ok(())
    }

    /// What the system is actually told. `kill_on_close` is always set: a child outliving the app is the one
    /// failure that never has a good reason.
    pub fn plan(&self) -> Result<Plan, LimitError> {
        self.validate()?;
        Ok(Plan {
            kill_on_close: true,
            process_memory: self.memory_bytes,
            job_memory: self.job_memory_bytes,
            active_processes: self.active_processes,
            // The system takes hundredths of a percent, so 25 becomes 2500.
            cpu_rate_hundredths: self.cpu_percent.map(|p| p * 100),
            wall_clock_ms: self.wall_clock_ms,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    pub kill_on_close: bool,
    pub process_memory: Option<u64>,
    pub job_memory: Option<u64>,
    pub active_processes: Option<u32>,
    pub cpu_rate_hundredths: Option<u32>,
    pub wall_clock_ms: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_permissive_but_still_kill_on_close() {
        let plan = JobLimits::default().plan().unwrap();
        assert!(plan.kill_on_close);
        assert_eq!(plan.process_memory, None);
    }

    #[test]
    fn a_zero_processor_share_is_refused() {
        let l = JobLimits { cpu_percent: Some(0), ..Default::default() };
        assert!(l.validate().is_err());
    }

    #[test]
    fn more_than_the_whole_processor_is_refused() {
        let l = JobLimits { cpu_percent: Some(101), ..Default::default() };
        assert!(l.validate().is_err());
    }

    #[test]
    fn a_tiny_memory_limit_is_refused() {
        let l = JobLimits { memory_bytes: Some(4096), ..Default::default() };
        assert!(l.validate().is_err());
    }

    #[test]
    fn the_job_ceiling_cannot_be_below_the_process_ceiling() {
        let l = JobLimits { memory_bytes: Some(512 << 20), job_memory_bytes: Some(256 << 20), ..Default::default() };
        assert!(l.validate().is_err());
    }

    #[test]
    fn the_processor_share_is_converted_to_hundredths() {
        let l = JobLimits { cpu_percent: Some(25), ..Default::default() };
        assert_eq!(l.plan().unwrap().cpu_rate_hundredths, Some(2500));
    }

    #[test]
    fn a_sensible_configuration_plans_cleanly() {
        let l = JobLimits {
            memory_bytes: Some(256 << 20),
            job_memory_bytes: Some(1 << 30),
            cpu_percent: Some(50),
            active_processes: Some(8),
            wall_clock_ms: Some(60_000),
        };
        let plan = l.plan().unwrap();
        assert_eq!(plan.active_processes, Some(8));
        assert_eq!(plan.job_memory, Some(1 << 30));
        assert!(plan.kill_on_close);
    }
}
