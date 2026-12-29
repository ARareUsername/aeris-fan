use fan_core::{BackdropMode, ThemeMode};
use windows::core::{w, HSTRING};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::{
    ID2D1HwndRenderTarget, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, DWRITE_PIXEL_GEOMETRY_FLAT, DWRITE_RENDERING_MODE_GDI_NATURAL,
    DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::SetProcessDPIAware;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppRGBA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

#[derive(Debug, Clone, Copy)]
pub struct Rgb {
    pub r: f32,
    pub g: f32,
    pub b: f32,
}

impl Rgb {
    pub const fn new(r: f32, g: f32, b: f32) -> Self {
        Self { r, g, b }
    }

    pub fn to_d2d(self, a: f32) -> D2D1_COLOR_F {
        D2D1_COLOR_F {
            r: self.r,
            g: self.g,
            b: self.b,
            a,
        }
    }

    pub fn mix(self, other: Self, t: f32) -> Self {
        let k = t.clamp(0.0, 1.0);
        Self {
            r: self.r + (other.r - self.r) * k,
            g: self.g + (other.g - self.g) * k,
            b: self.b + (other.b - self.b) * k,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub is_dark: bool,
    /// Deep wallpaper-tinted frosted glass clear color (matches fursonek/smooth).
    pub window_bg: D2D1_COLOR_F,
    pub sidebar_bg: D2D1_COLOR_F,
    pub window_border: D2D1_COLOR_F,
    pub row_bg: D2D1_COLOR_F,
    pub row_bg_hover: D2D1_COLOR_F,
    pub row_border: D2D1_COLOR_F,
    pub pill_track: D2D1_COLOR_F,
    pub pill_active: D2D1_COLOR_F,
    pub pill_hover: D2D1_COLOR_F,
    pub dropdown_bg: D2D1_COLOR_F,
    pub popover_bg: D2D1_COLOR_F,
    pub text: D2D1_COLOR_F,
    pub text_muted: D2D1_COLOR_F,
    pub accent: D2D1_COLOR_F,
    pub accent_soft: D2D1_COLOR_F,
    pub toggle_thumb: D2D1_COLOR_F,
    pub grid_line: D2D1_COLOR_F,
    pub plot_bg: D2D1_COLOR_F,
    pub plot_border: D2D1_COLOR_F,
}

pub const ACCENT_PRESETS: [(&str, u32); 8] = [
    ("#6CA8FF", 0x6CA8FF), // Blue
    ("#A78BFA", 0xA78BFA), // Purple
    ("#F472B6", 0xF472B6), // Pink
    ("#FB7185", 0xFB7185), // Coral
    ("#F59E42", 0xF59E42), // Amber
    ("#4ADE80", 0x4ADE80), // Green
    ("#2DD4BF", 0x2DD4BF), // Teal
    ("#E5E7EB", 0xE5E7EB), // Neutral White
];

pub fn parse_hex_rgb(hex: &str) -> Option<Rgb> {
    let s = hex.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some(Rgb::new(
        ((v >> 16) & 0xFF) as f32 / 255.0,
        ((v >> 8) & 0xFF) as f32 / 255.0,
        (v & 0xFF) as f32 / 255.0,
    ))
}

impl Palette {
    pub fn from_ui(mode: ThemeMode, backdrop: BackdropMode, accent_hex: &str) -> Self {
        let is_dark = match mode {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => system_prefers_dark(),
        };
        let (wp_accent, avg_raw) = extract_wallpaper_colors()
            .unwrap_or_else(|| (read_dwm_accent().unwrap_or(Rgb::new(0.84, 0.65, 0.37)), Rgb::new(0.18, 0.16, 0.13)));
        let custom = parse_hex_rgb(accent_hex);
        Self::build(is_dark, backdrop, custom, wp_accent, avg_raw)
    }

    pub fn build(is_dark: bool, backdrop: BackdropMode, custom_accent: Option<Rgb>, wp_accent: Rgb, avg_raw: Rgb) -> Self {
        let accent_rgb = if let Some(c) = custom_accent {
            c
        } else {
            let (h, s, _l) = rgb_to_hsl(wp_accent);
            // Normalize saturation/lightness to Smooth's warm, refined tone (never garish neon).
            if is_dark {
                hsl_to_rgb(h, s.clamp(0.36, 0.62), 0.63)
            } else {
                hsl_to_rgb(h, s.clamp(0.42, 0.68), 0.44)
            }
        };

        if is_dark {
            let base = Rgb::new(0.070, 0.068, 0.065).mix(avg_raw, 0.10);
            let side = Rgb::new(0.048, 0.046, 0.044).mix(avg_raw, 0.08);
            let pop = Rgb::new(0.125, 0.120, 0.115).mix(avg_raw, 0.10);
            let (win_alpha, side_alpha) = match backdrop {
                BackdropMode::Live => (0.64, 0.42),
                BackdropMode::Wallpaper => (0.56, 0.38),
                BackdropMode::Solid => (1.0, 1.0),
            };
            Self {
                is_dark: true,
                window_bg: base.to_d2d(win_alpha),
                sidebar_bg: side.to_d2d(side_alpha),
                window_border: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.12 },
                row_bg: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.075 },
                row_bg_hover: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.115 },
                row_border: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.10 },
                pill_track: D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.36 },
                pill_active: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.16 },
                pill_hover: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.10 },
                dropdown_bg: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.10 },
                popover_bg: pop.to_d2d(0.96),
                text: D2D1_COLOR_F { r: 0.95, g: 0.95, b: 0.94, a: 0.96 },
                text_muted: D2D1_COLOR_F { r: 0.82, g: 0.81, b: 0.79, a: 0.68 },
                accent: accent_rgb.to_d2d(1.0),
                accent_soft: accent_rgb.to_d2d(0.24),
                toggle_thumb: D2D1_COLOR_F { r: 0.10, g: 0.09, b: 0.08, a: 0.95 },
                grid_line: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.14 },
                plot_bg: D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.30 },
                plot_border: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.14 },
            }
        } else {
            let base = Rgb::new(0.955, 0.952, 0.948).mix(avg_raw, 0.06);
            let side = Rgb::new(0.920, 0.917, 0.913).mix(avg_raw, 0.06);
            let pop = Rgb::new(0.975, 0.972, 0.968).mix(avg_raw, 0.05);
            let (win_alpha, side_alpha) = match backdrop {
                BackdropMode::Live => (0.70, 0.45),
                BackdropMode::Wallpaper => (0.62, 0.40),
                BackdropMode::Solid => (1.0, 1.0),
            };
            Self {
                is_dark: false,
                window_bg: base.to_d2d(win_alpha),
                sidebar_bg: side.to_d2d(side_alpha),
                window_border: D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.12 },
                row_bg: D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.045 },
                row_bg_hover: D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.08 },
                row_border: D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.08 },
                pill_track: D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.09 },
                pill_active: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.90 },
                pill_hover: D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.06 },
                dropdown_bg: D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.07 },
                popover_bg: pop.to_d2d(0.97),
                text: D2D1_COLOR_F { r: 0.10, g: 0.10, b: 0.11, a: 0.96 },
                text_muted: D2D1_COLOR_F { r: 0.25, g: 0.25, b: 0.27, a: 0.68 },
                accent: accent_rgb.to_d2d(1.0),
                accent_soft: accent_rgb.to_d2d(0.24),
                toggle_thumb: D2D1_COLOR_F { r: 0.98, g: 0.98, b: 0.98, a: 0.98 },
                grid_line: D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.12 },
                plot_bg: D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.035 },
                plot_border: D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.12 },
            }
        }
    }
}

/// Interruption-ready damped harmonic spring (matches Smooth's "springy" + "snappy" feel).
#[derive(Debug, Clone, Copy)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
}

impl Spring {
    pub const fn new(initial: f32) -> Self {
        Self {
            value: initial,
            velocity: 0.0,
            target: initial,
        }
    }

    pub fn set_target(&mut self, target: f32, animated: bool) {
        self.target = target;
        if !animated {
            self.value = target;
            self.velocity = 0.0;
        }
    }

    /// Advances the spring by `dt` seconds. Returns `true` if still moving.
    pub fn step(&mut self, dt: f32) -> bool {
        let dt = dt.clamp(0.001, 0.033);
        // Snappy underdamped spring tuned for 144Hz monitors (crisp, fast settle, subtle bounce).
        const STIFFNESS: f32 = 640.0;
        const DAMPING: f32 = 31.0;
        let force = (self.target - self.value) * STIFFNESS - self.velocity * DAMPING;
        self.velocity += force * dt;
        self.value += self.velocity * dt;

        if (self.target - self.value).abs() < 0.0015 && self.velocity.abs() < 0.01 {
            self.value = self.target;
            self.velocity = 0.0;
            false
        } else {
            true
        }
    }
}

pub fn system_prefers_dark() -> bool {
    let mut val: u32 = 0;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut val as *mut u32 as *mut _),
            Some(&mut size),
        )
        .is_ok()
    };
    if ok {
        val == 0
    } else {
        true
    }
}

fn read_dwm_accent() -> Option<Rgb> {
    let mut abgr: u32 = 0;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\DWM"),
            w!("AccentColor"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut abgr as *mut u32 as *mut _),
            Some(&mut size),
        )
        .ok().ok()?;
    }
    let r = (abgr & 0xFF) as f32 / 255.0;
    let g = ((abgr >> 8) & 0xFF) as f32 / 255.0;
    let b = ((abgr >> 16) & 0xFF) as f32 / 255.0;
    Some(Rgb::new(r, g, b))
}

fn get_wallpaper_path() -> Option<String> {
    let mut buf = [0u16; 520];
    unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32,
            Some(buf.as_mut_ptr() as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .ok()?;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let path = String::from_utf16_lossy(&buf[..end]);
    if path.is_empty() { None } else { Some(path) }
}

/// Samples the current desktop wallpaper down to 32x32 via built-in Windows WIC.
fn extract_wallpaper_colors() -> Option<(Rgb, Rgb)> {
    let path = get_wallpaper_path()?;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let hpath = HSTRING::from(&path);
        let decoder = factory
            .CreateDecoderFromFilename(
                &hpath,
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let scaler = factory.CreateBitmapScaler().ok()?;
        scaler
            .Initialize(&frame, 32, 32, WICBitmapInterpolationModeFant)
            .ok()?;
        let conv = factory.CreateFormatConverter().ok()?;
        conv.Initialize(
            &scaler,
            &GUID_WICPixelFormat32bppRGBA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
        .ok()?;

        let mut pixels = vec![0u8; 32 * 32 * 4];
        conv.CopyPixels(std::ptr::null(), 32 * 4, &mut pixels).ok()?;
        Some(pick_palette_from_rgba(&pixels))
    }
}

/// Quantizes RGBA pixels into hue buckets and selects the strongest tasteful accent + average tint.
pub fn pick_palette_from_rgba(rgba: &[u8]) -> (Rgb, Rgb) {
    let mut avg_r = 0.0f64;
    let mut avg_g = 0.0f64;
    let mut avg_b = 0.0f64;
    let mut count = 0.0f64;

    // 24 hue buckets (15 degrees each) weighted by saturation * mid-lightness.
    let mut buckets = [(0.0f64, 0.0f64, 0.0f64, 0.0f64); 24];

    for px in rgba.chunks_exact(4) {
        let r = px[0] as f32 / 255.0;
        let g = px[1] as f32 / 255.0;
        let b = px[2] as f32 / 255.0;
        avg_r += r as f64;
        avg_g += g as f64;
        avg_b += b as f64;
        count += 1.0;

        let (h, s, l) = rgb_to_hsl(Rgb::new(r, g, b));
        if s > 0.14 && (0.14..=0.84).contains(&l) {
            let mid_weight = 1.0 - (l - 0.48).abs() * 1.4;
            let w = (s as f64).powf(1.35) * (mid_weight.max(0.15) as f64);
            let idx = ((h * 24.0).floor() as usize).min(23);
            buckets[idx].0 += w;
            buckets[idx].1 += r as f64 * w;
            buckets[idx].2 += g as f64 * w;
            buckets[idx].3 += b as f64 * w;
        }
    }

    let avg = if count > 0.0 {
        Rgb::new(
            (avg_r / count) as f32,
            (avg_g / count) as f32,
            (avg_b / count) as f32,
        )
    } else {
        Rgb::new(0.15, 0.15, 0.15)
    };

    let best = buckets
        .iter()
        .max_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))
        .copied()
        .unwrap_or((0.0, 0.0, 0.0, 0.0));

    let accent = if best.0 > 0.01 {
        Rgb::new(
            (best.1 / best.0) as f32,
            (best.2 / best.0) as f32,
            (best.3 / best.0) as f32,
        )
    } else {
        Rgb::new(0.84, 0.65, 0.37)
    };

    (accent, avg)
}

pub fn rgb_to_hsl(c: Rgb) -> (f32, f32, f32) {
    let max = c.r.max(c.g).max(c.b);
    let min = c.r.min(c.g).min(c.b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d < 1e-5 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if (max - c.r).abs() < 1e-5 {
        (c.g - c.b) / d + if c.g < c.b { 6.0 } else { 0.0 }
    } else if (max - c.g).abs() < 1e-5 {
        (c.b - c.r) / d + 2.0
    } else {
        (c.r - c.g) / d + 4.0
    };
    h /= 6.0;
    (h.rem_euclid(1.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

pub fn hsl_to_rgb(h: f32, s: f32, l: f32) -> Rgb {
    if s < 1e-5 {
        return Rgb::new(l, l, l);
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hue = |mut t: f32| {
        if t < 0.0 { t += 1.0; }
        if t > 1.0 { t -= 1.0; }
        if t < 1.0 / 6.0 { return p + (q - p) * 6.0 * t; }
        if t < 0.5 { return q; }
        if t < 2.0 / 3.0 { return p + (q - p) * (2.0 / 3.0 - t) * 6.0; }
        p
    };
    Rgb::new(hue(h + 1.0 / 3.0), hue(h), hue(h - 1.0 / 3.0))
}

/// Enable Per-Monitor V2 DPI awareness (falls back to System DPI on older Windows).
pub unsafe fn enable_per_monitor_dpi() {
    if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_err() {
        let _ = SetProcessDPIAware();
    }
}

/// Configure Direct2D + DirectWrite for crisp text on premultiplied-alpha glass surfaces.
/// At 100%-125% scaling, GDI_NATURAL snaps vertical stems to whole pixels with higher contrast.
pub unsafe fn configure_crisp_rt(
    rt: &ID2D1HwndRenderTarget,
    dwrite: &IDWriteFactory,
    dpi_scale: f32,
) {
    rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
    let mode = if dpi_scale <= 1.25 {
        DWRITE_RENDERING_MODE_GDI_NATURAL
    } else {
        DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC
    };
    if let Ok(params) =
        dwrite.CreateCustomRenderingParams(1.8, 1.0, 0.0, DWRITE_PIXEL_GEOMETRY_FLAT, mode)
    {
        rt.SetTextRenderingParams(&params);
    }
}

/// Snap a DIP coordinate to the nearest physical pixel boundary.
#[inline]
pub fn snap_px(v: f32, scale: f32) -> f32 {
    (v * scale).round() / scale
}

/// Snap a 1px stroke coordinate to a physical pixel center so Direct2D doesn't blur it across 2px.
#[inline]
pub fn snap_half_px(v: f32, scale: f32) -> f32 {
    ((v * scale).floor() + 0.5) / scale
}

/// Return a physical-pixel-aligned stroke width (~1 DIP) and half-stroke inset.
#[inline]
pub fn crisp_stroke(scale: f32) -> (f32, f32) {
    let px = scale.round().max(1.0);
    let w = px / scale;
    (w, w * 0.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_converges_with_slight_bounce() {
        let mut s = Spring::new(0.0);
        s.set_target(1.0, true);
        let mut max_val = 0.0f32;
        let mut steps = 0;
        while s.step(1.0 / 60.0) && steps < 200 {
            max_val = max_val.max(s.value);
            steps += 1;
        }
        assert!(max_val > 1.01, "expected snappy spring overshoot, got {max_val}");
        assert!((s.value - 1.0).abs() < 0.002);
    }

    #[test]
    fn palette_extracts_warm_accent_from_ochre_pixels() {
        // Simulated warm ochre + dark grey pixels like the user's painting wallpaper
        let mut rgba = Vec::new();
        for _ in 0..20 {
            rgba.extend_from_slice(&[205, 152, 72, 255]);
        }
        for _ in 0..40 {
            rgba.extend_from_slice(&[45, 44, 42, 255]);
        }
        let (accent, _avg) = pick_palette_from_rgba(&rgba);
        assert!(accent.r > accent.g && accent.g > accent.b);
    }
}
