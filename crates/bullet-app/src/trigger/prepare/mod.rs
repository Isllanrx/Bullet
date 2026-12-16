use super::*;

tokio::task_local! {
    static PREP: Prep;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Prep {
    Arm,
    Warm,
}

impl Prep {
    pub(super) fn current() -> Self {
        PREP.try_with(|prep| *prep).unwrap_or(Self::Arm)
    }

    pub(super) fn level(self, arm: tracing::Level) -> tracing::Level {
        match self {
            Self::Arm => arm,
            Self::Warm => tracing::Level::DEBUG,
        }
    }

    pub(super) async fn scope<F: std::future::Future>(self, work: F) -> F::Output {
        PREP.scope(self, work).await
    }
}

macro_rules! prep_event {
    ($arm:ident, $($rest:tt)+) => {{
        let level = super::Prep::current().level(tracing::Level::$arm);
        if level == tracing::Level::ERROR {
            tracing::error!($($rest)+);
        } else if level == tracing::Level::WARN {
            tracing::warn!($($rest)+);
        } else if level == tracing::Level::INFO {
            tracing::info!($($rest)+);
        } else {
            tracing::debug!($($rest)+);
        }
    }};
}

pub(super) mod extract;
pub(super) mod mods;
pub(super) mod paths;
pub(super) mod skins;

#[cfg(test)]
mod prep_tests {
    use super::Prep;
    use tracing::Level;

    #[tokio::test]
    async fn a_warm_prepares_quietly_and_an_arm_keeps_its_levels() {
        assert_eq!(Prep::current(), Prep::Arm);
        assert_eq!(Prep::Arm.level(Level::INFO), Level::INFO);
        assert_eq!(Prep::Arm.level(Level::WARN), Level::WARN);
        let inside = Prep::Warm.scope(async { Prep::current() }).await;
        assert_eq!(inside, Prep::Warm);
        for level in [Level::ERROR, Level::WARN, Level::INFO] {
            assert_eq!(Prep::Warm.level(level), Level::DEBUG);
        }
        assert_eq!(Prep::current(), Prep::Arm);
    }
}
