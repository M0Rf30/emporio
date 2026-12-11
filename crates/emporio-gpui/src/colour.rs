//! Colour arithmetic for deriving the roles of a theme from a few given colours: mixing in
//! Oklab, WCAG contrast, and hex parsing.

use gpui::Rgba;

fn to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn from_linear(c: f32) -> f32 {
    let c = c.clamp(0., 1.);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1. / 2.4) - 0.055
    }
}

fn to_oklab(c: Rgba) -> [f32; 3] {
    let (r, g, b) = (to_linear(c.r), to_linear(c.g), to_linear(c.b));
    let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_8 * m - 0.808_675_77 * s,
    ]
}

fn from_oklab([lightness, a, b]: [f32; 3], alpha: f32) -> Rgba {
    let l = (lightness + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m = (lightness - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s = (lightness - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    Rgba {
        r: from_linear(4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_93 * s),
        g: from_linear(-1.268_438 * l + 2.609_757_4 * m - 0.341_319_4 * s),
        b: from_linear(-0.004_196_086 * l - 0.703_418_6 * m + 1.707_614_7 * s),
        a: alpha,
    }
}

/// `a` moved `t` (0 to 1) of the way to `b`, in Oklab; the alpha is mixed linearly.
pub fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let (x, y) = (to_oklab(a), to_oklab(b));
    let lerp = |p: f32, q: f32| p + (q - p) * t;
    from_oklab(
        [lerp(x[0], y[0]), lerp(x[1], y[1]), lerp(x[2], y[2])],
        lerp(a.a, b.a),
    )
}

/// `c` with another alpha.
pub fn with_alpha(mut c: Rgba, alpha: f32) -> Rgba {
    c.a = alpha;
    c
}

/// `c` without its alpha.
pub fn opaque(c: Rgba) -> Rgba {
    with_alpha(c, 1.)
}

/// WCAG relative luminance, ignoring the alpha.
pub fn luminance(c: Rgba) -> f32 {
    0.2126 * to_linear(c.r) + 0.7152 * to_linear(c.g) + 0.0722 * to_linear(c.b)
}

/// WCAG contrast ratio, 1 to 21, ignoring the alpha.
pub fn contrast(a: Rgba, b: Rgba) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Whether text on `bg` would be light.
pub fn is_dark(bg: Rgba) -> bool {
    luminance(bg) < 0.179
}

/// `c`, moved towards `toward` just far enough to reach the contrast `min` against every
/// colour of `against`; unchanged when it already does.
pub fn readable(c: Rgba, toward: Rgba, against: &[Rgba], min: f32) -> Rgba {
    let ok = |c: Rgba| against.iter().all(|&bg| contrast(c, bg) >= min);
    if ok(c) {
        return c;
    }
    for step in 1..=50 {
        let candidate = mix(c, toward, step as f32 / 50.);
        if ok(candidate) {
            return candidate;
        }
    }
    toward
}

/// Near-black or near-white, whichever reads better on `fill`.
pub fn on(fill: Rgba) -> Rgba {
    let dark = Rgba {
        r: 0.03,
        g: 0.04,
        b: 0.04,
        a: 1.,
    };
    let light = Rgba {
        r: 0.97,
        g: 0.98,
        b: 0.97,
        a: 1.,
    };
    if contrast(fill, dark) >= contrast(fill, light) {
        dark
    } else {
        light
    }
}

/// `#rrggbb` or `#rrggbbaa`.
pub fn parse_hex(text: &str) -> Option<Rgba> {
    let digits = text.trim().strip_prefix('#')?;
    if !digits.is_ascii() || !matches!(digits.len(), 6 | 8) {
        return None;
    }
    let channel = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).ok();
    let a = if digits.len() == 8 { channel(6)? } else { 255 };
    Some(Rgba {
        r: f32::from(channel(0)?) / 255.,
        g: f32::from(channel(2)?) / 255.,
        b: f32::from(channel(4)?) / 255.,
        a: f32::from(a) / 255.,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Rgba {
        parse_hex(text).unwrap()
    }

    #[test]
    fn hex_has_six_or_eight_digits() {
        let c = hex("#1e90ff80");
        assert!((c.r - 30. / 255.).abs() < 1e-6);
        assert!((c.a - 128. / 255.).abs() < 1e-6);
        assert_eq!(hex("#ffffff").a, 1.);
        for bad in ["", "ffffff", "#fff", "#12345g", "#1234567", "#ééé"] {
            assert!(parse_hex(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn mixing_keeps_the_ends_and_lands_between() {
        let (black, white) = (hex("#000000"), hex("#ffffff"));
        assert!((mix(black, white, 0.).r).abs() < 1e-3);
        assert!((mix(black, white, 1.).r - 1.).abs() < 1e-3);
        let mid = mix(black, white, 0.5);
        assert!(mid.r > 0.3 && mid.r < 0.7);
        assert!((mid.r - mid.g).abs() < 1e-3 && (mid.g - mid.b).abs() < 1e-3);
    }

    #[test]
    fn readable_moves_only_when_needed() {
        let (bg, fg) = (hex("#202020"), hex("#f0f0f0"));
        let fine = hex("#c0c0c0");
        assert_eq!(readable(fine, fg, &[bg], 4.5), fine);
        let dim = hex("#303030");
        let fixed = readable(dim, fg, &[bg], 4.5);
        assert!(contrast(fixed, bg) >= 4.5);
    }

    #[test]
    fn on_picks_the_readable_side() {
        assert!(luminance(on(hex("#102030"))) > 0.5);
        assert!(luminance(on(hex("#f0e0a0"))) < 0.5);
    }
}
