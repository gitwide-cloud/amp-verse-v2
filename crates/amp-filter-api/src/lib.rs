//! Trusted local processing interface. External executables never run in the audio callback.
pub struct Settings {
    pub auto_tune_strength: f32,
    pub robot_hz: u32,
    pub robot_mix: f32,
    pub flanger_rate_hz: f32,
    pub flanger_depth_ms: f32,
    pub flanger_mix: f32,
    pub reverb_decay_ms: u32,
    pub reverb_mix: f32,
    pub lofi_bits: u8,
    pub lofi_hold_frames: u8,
    pub lofi_mix: f32,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            auto_tune_strength: 0.,
            robot_hz: 100,
            robot_mix: 0.,
            flanger_rate_hz: 0.5,
            flanger_depth_ms: 4.,
            flanger_mix: 0.,
            reverb_decay_ms: 1000,
            reverb_mix: 0.,
            lofi_bits: 8,
            lofi_hold_frames: 3,
            lofi_mix: 0.,
        }
    }
}
pub enum Change<'a> {
    Tune(Option<&'a str>, f32),
    Robot(u32, f32),
    LoFi(u8, u8, f32),
    Flanger(f32, f32, f32),
    Reverb(u32, f32),
}
pub trait Processor: Send {
    fn configure(&mut self, change: Change<'_>) -> Result<(), &'static str>;
    fn settings(&self) -> Settings;
    fn clear(&mut self);
    fn before_echo(&mut self, pair: [f32; 2]) -> [f32; 2];
    fn after_echo(&mut self, pair: [f32; 2]) -> [f32; 2];
}
pub type Factory = fn() -> Box<dyn Processor>;
