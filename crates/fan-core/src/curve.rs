use crate::types::{FanCurve, Profile};

/// Linearly interpolates fan speed % for `temp_c` across curve points (clamped to bounds).
pub fn interpolate(curve: &FanCurve, temp_c: u16) -> u8 {
    if curve.points.is_empty() {
        return 50;
    }
    let mut pts = curve.points.clone();
    pts.sort_by_key(|p| p.temp_c);

    let first = pts[0];
    if temp_c <= first.temp_c as u16 {
        return first.speed_pct.min(100);
    }
    let last = pts[pts.len() - 1];
    if temp_c >= last.temp_c as u16 {
        return last.speed_pct.min(100);
    }

    for pair in pts.windows(2) {
        let lo = pair[0];
        let hi = pair[1];
        if temp_c >= lo.temp_c as u16 && temp_c <= hi.temp_c as u16 {
            let span = hi.temp_c.saturating_sub(lo.temp_c);
            if span == 0 {
                return hi.speed_pct.min(100);
            }
            let frac = (temp_c - lo.temp_c as u16) as f32 / span as f32;
            let pct = lo.speed_pct as f32 + frac * (hi.speed_pct as f32 - lo.speed_pct as f32);
            return pct.round().clamp(0.0, 100.0) as u8;
        }
    }
    last.speed_pct.min(100)
}

#[derive(Debug, Default, Clone)]
pub struct CurveEvaluator {
    last_cpu_pct: Option<u8>,
    last_gpu_pct: Option<u8>,
    last_cpu_temp: Option<u16>,
    last_gpu_temp: Option<u16>,
}

impl CurveEvaluator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn evaluate_profile(
        &mut self,
        profile: &Profile,
        cpu_temp: u16,
        gpu_temp: u16,
        hysteresis_c: u8,
        max_step: u8,
    ) -> (u8, u8) {
        let empty = FanCurve { points: Vec::new() };
        let cpu_curve = profile.cpu_curve.as_ref().unwrap_or(&empty);
        let gpu_curve = profile.gpu_curve.as_ref().unwrap_or(&empty);

        let (curve_cpu, curve_gpu) =
            self.compute_targets(cpu_curve, gpu_curve, profile.linked, cpu_temp, gpu_temp, hysteresis_c);

        let target_cpu = profile.manual_cpu_pct.unwrap_or(curve_cpu);
        let target_gpu = profile.manual_gpu_pct.unwrap_or(curve_gpu);

        self.smooth_and_store(target_cpu, target_gpu, max_step)
    }

    pub fn evaluate_curves(
        &mut self,
        cpu_curve: &FanCurve,
        gpu_curve: &FanCurve,
        linked: bool,
        cpu_temp: u16,
        gpu_temp: u16,
        hysteresis_c: u8,
        max_step: u8,
    ) -> (u8, u8) {
        let (target_cpu, target_gpu) =
            self.compute_targets(cpu_curve, gpu_curve, linked, cpu_temp, gpu_temp, hysteresis_c);
        self.smooth_and_store(target_cpu, target_gpu, max_step)
    }

    fn compute_targets(
        &mut self,
        cpu_curve: &FanCurve,
        gpu_curve: &FanCurve,
        linked: bool,
        cpu_temp: u16,
        gpu_temp: u16,
        hysteresis_c: u8,
    ) -> (u8, u8) {
        if linked {
            let max_temp = cpu_temp.max(gpu_temp);
            let eff = apply_hysteresis(self.last_cpu_temp, max_temp, hysteresis_c);
            self.last_cpu_temp = Some(eff);
            self.last_gpu_temp = Some(eff);
            let pct = interpolate(cpu_curve, eff);
            (pct, pct)
        } else {
            let eff_cpu = apply_hysteresis(self.last_cpu_temp, cpu_temp, hysteresis_c);
            let eff_gpu = apply_hysteresis(self.last_gpu_temp, gpu_temp, hysteresis_c);
            self.last_cpu_temp = Some(eff_cpu);
            self.last_gpu_temp = Some(eff_gpu);
            (interpolate(cpu_curve, eff_cpu), interpolate(gpu_curve, eff_gpu))
        }
    }

    fn smooth_and_store(&mut self, target_cpu: u8, target_gpu: u8, max_step: u8) -> (u8, u8) {
        let out_cpu = apply_ramp(self.last_cpu_pct, target_cpu, max_step);
        let out_gpu = apply_ramp(self.last_gpu_pct, target_gpu, max_step);
        self.last_cpu_pct = Some(out_cpu);
        self.last_gpu_pct = Some(out_gpu);
        (out_cpu, out_gpu)
    }
}

fn apply_hysteresis(prev: Option<u16>, current: u16, hysteresis_c: u8) -> u16 {
    match prev {
        // Hold previous effective temp on small drops so fans don't oscillate.
        Some(last) if current < last && last - current < hysteresis_c as u16 => last,
        _ => current,
    }
}

fn apply_ramp(prev: Option<u8>, target: u8, max_step: u8) -> u8 {
    let target = target.min(100);
    let Some(last) = prev else {
        return target;
    };
    if max_step == 0 {
        return target;
    }
    if target > last {
        last.saturating_add(max_step).min(target)
    } else {
        last.saturating_sub(max_step).max(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{CurvePoint, FanMode};

    fn sample_curve(pts: &[(u8, u8)]) -> FanCurve {
        FanCurve {
            points: pts
                .iter()
                .map(|&(temp_c, speed_pct)| CurvePoint { temp_c, speed_pct })
                .collect(),
        }
    }

    #[test]
    fn interpolate_empty_and_clamping() {
        let empty = FanCurve { points: vec![] };
        assert_eq!(interpolate(&empty, 60), 50);

        let curve = sample_curve(&[(40, 20), (80, 100)]);
        assert_eq!(interpolate(&curve, 20), 20);
        assert_eq!(interpolate(&curve, 40), 20);
        assert_eq!(interpolate(&curve, 60), 60);
        assert_eq!(interpolate(&curve, 80), 100);
        assert_eq!(interpolate(&curve, 95), 100);
    }

    #[test]
    fn hysteresis_holds_small_drops_and_releases() {
        let curve = sample_curve(&[(50, 30), (80, 90)]);
        let mut eval = CurveEvaluator::new();

        // Initial tick at 70°C -> 70%.
        assert_eq!(eval.evaluate_curves(&curve, &curve, false, 70, 70, 3, 0), (70, 70));
        // Small drop (2°C < 3°C) holds 70°C.
        assert_eq!(eval.evaluate_curves(&curve, &curve, false, 68, 68, 3, 0), (70, 70));
        // Rising temp updates immediately.
        assert_eq!(eval.evaluate_curves(&curve, &curve, false, 75, 75, 3, 0), (80, 80));
        // Drop of 3°C (>= 3°C) releases hysteresis -> 72°C -> 74%.
        assert_eq!(eval.evaluate_curves(&curve, &curve, false, 72, 72, 3, 0), (74, 74));
    }

    #[test]
    fn ramp_smoothing_limits_step_per_tick() {
        let curve = sample_curve(&[(40, 20), (80, 100)]);
        let mut eval = CurveEvaluator::new();

        assert_eq!(eval.evaluate_curves(&curve, &curve, false, 40, 40, 0, 10), (20, 20));
        assert_eq!(eval.evaluate_curves(&curve, &curve, false, 80, 80, 0, 10), (30, 30));
        assert_eq!(eval.evaluate_curves(&curve, &curve, false, 80, 80, 0, 10), (40, 40));
        // max_step == 0 disables smoothing.
        assert_eq!(eval.evaluate_curves(&curve, &curve, false, 80, 80, 0, 0), (100, 100));
        // Ramp down also respects max_step.
        assert_eq!(eval.evaluate_curves(&curve, &curve, false, 40, 40, 0, 15), (85, 85));
    }

    #[test]
    fn linked_vs_independent_and_manual_override() {
        let cpu_curve = sample_curve(&[(40, 20), (80, 100)]);
        let gpu_curve = sample_curve(&[(40, 40), (80, 80)]);
        let mut eval = CurveEvaluator::new();

        // Linked uses max(50, 70) = 70 on cpu_curve -> 80% for both.
        assert_eq!(eval.evaluate_curves(&cpu_curve, &gpu_curve, true, 50, 70, 0, 0), (80, 80));

        // Independent evaluates each curve separately.
        eval.reset();
        assert_eq!(eval.evaluate_curves(&cpu_curve, &gpu_curve, false, 50, 70, 0, 0), (40, 70));

        // Manual override replaces curve output for the specified fan.
        eval.reset();
        let profile = Profile {
            mode: FanMode::Custom,
            linked: false,
            manual_cpu_pct: Some(65),
            manual_gpu_pct: None,
            cpu_curve: Some(cpu_curve),
            gpu_curve: Some(gpu_curve),
        };
        assert_eq!(eval.evaluate_profile(&profile, 50, 70, 0, 0), (65, 70));
    }
}
