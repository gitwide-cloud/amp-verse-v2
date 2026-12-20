//! Original set-shaping policy shared across playback platforms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnergyStyle {
    Chill,
    Steady,
    Hype,
}

/// Normalized 0..1 target; progress is a finite fraction of the planned set.
/// Callers choose the duration/cycle explicitly and preserve user target curves.
pub fn style_energy_target(style: EnergyStyle, progress: f64) -> Option<f64> {
    if !progress.is_finite() {
        return None;
    }
    let knots: &[(f64, f64)] = match style {
        EnergyStyle::Chill => &[(0., 3.), (0.5, 5.), (1., 4.)],
        EnergyStyle::Steady => &[(0., 5.), (0.33, 6.), (0.67, 6.), (1., 5.)],
        EnergyStyle::Hype => &[
            (0., 5.),
            (0.35, 7.),
            (0.46, 6.),
            (0.7, 8.5),
            (0.82, 9.),
            (1., 7.),
        ],
    };
    let progress = progress.clamp(0., 1.);
    let pair = knots.windows(2).find(|p| progress <= p[1].0)?;
    let fraction = (progress - pair[0].0) / (pair[1].0 - pair[0].0);
    let level = pair[0].1 + (pair[1].1 - pair[0].1) * fraction;
    Some((level - 1.) / 9.)
}

/// Adjacent energy levels remain inexpensive; larger leaps grow quadratically.
pub fn energy_jump_cost(a: f64, b: f64) -> f64 {
    if ![a, b]
        .iter()
        .all(|v| v.is_finite() && (0. ..=1.).contains(v))
    {
        return 1.;
    }
    let delta = (a - b).abs();
    let excess = (delta - 1. / 9.).max(0.);
    4. * delta + 24. * excess * excess
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn style_curves_peak_and_relax_without_invalid_targets() {
        for style in [EnergyStyle::Chill, EnergyStyle::Steady, EnergyStyle::Hype] {
            for n in 0..=100 {
                assert!((0. ..=1.).contains(&style_energy_target(style, n as f64 / 100.).unwrap()));
            }
            assert!(style_energy_target(style, f64::NAN).is_none());
        }
        let hype = |t| style_energy_target(EnergyStyle::Hype, t).unwrap();
        assert!(hype(0.) < hype(0.35));
        assert!(hype(0.35) < hype(0.7));
        assert!(hype(0.46) < hype(0.35));
        assert!(hype(0.82) > hype(0.7));
        assert!(hype(1.) < hype(0.7));
    }
    #[test]
    fn one_level_is_gentle_but_three_levels_are_more_than_triple() {
        let one = energy_jump_cost(0., 1. / 9.);
        assert!((one - 4. / 9.).abs() < 1e-12);
        assert!(energy_jump_cost(0., 3. / 9.) > 3. * one);
        assert_eq!(energy_jump_cost(0.2, 0.7), energy_jump_cost(0.7, 0.2));
        assert_eq!(energy_jump_cost(f64::NAN, 0.5), 1.);
    }
}
