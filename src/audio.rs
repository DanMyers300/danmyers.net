//! Tiny Web Audio chimes for moving and confirming in the menu.

use web_sys::{AudioContext, OscillatorType};

#[derive(Default)]
pub struct Audio {
    ctx: Option<AudioContext>,
}

impl Audio {
    fn ctx(&mut self) -> Option<&AudioContext> {
        if self.ctx.is_none() {
            self.ctx = AudioContext::new().ok();
        }
        let ctx = self.ctx.as_ref()?;
        let _ = ctx.resume();
        Some(ctx)
    }

    fn tone(&mut self, freq: f32, delay: f64, dur: f64, vol: f32) {
        let Some(ctx) = self.ctx() else { return };
        let _ = (|| -> Result<(), wasm_bindgen::JsValue> {
            let t = ctx.current_time() + delay;
            let osc = ctx.create_oscillator()?;
            osc.set_type(OscillatorType::Sine);
            osc.frequency().set_value_at_time(freq, t)?;
            let g = ctx.create_gain()?;
            g.gain().set_value_at_time(0.0001, t)?;
            g.gain().exponential_ramp_to_value_at_time(vol, t + 0.012)?;
            g.gain().exponential_ramp_to_value_at_time(0.0001, t + dur)?;
            osc.connect_with_audio_node(&g)?;
            g.connect_with_audio_node(&ctx.destination())?;
            osc.start_with_when(t)?;
            osc.stop_with_when(t + dur + 0.05)?;
            Ok(())
        })();
    }

    pub fn wake(&mut self) {
        self.ctx();
    }

    pub fn blip(&mut self) {
        self.tone(1046.5, 0.0, 0.22, 0.05);
        self.tone(1568.0, 0.045, 0.3, 0.04);
    }

    pub fn confirm(&mut self) {
        for (i, f) in [784.0, 1174.7, 1568.0, 2349.3].into_iter().enumerate() {
            self.tone(f, i as f64 * 0.065, 0.45, 0.05);
        }
    }
}
