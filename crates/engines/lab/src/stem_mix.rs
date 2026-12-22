pub fn gains(knobs: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|stem| {
        knobs
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != stem)
            .fold(1. + knobs[stem].clamp(-1., 0.), |gain, (_, other)| {
                gain * (1. - other.clamp(0., 1.))
            })
    })
}
pub fn changed(knobs: [f32; 3]) -> bool {
    gains(knobs) != [1.; 3]
}
