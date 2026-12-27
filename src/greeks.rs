//! Kotak sends no greeks, so implied volatility and delta are worked out here (Black-76 on the forward).

fn cdf(x: f64) -> f64 {
    // Abramowitz-Stegun 7.1.26, error below 1.5e-7.
    let z = x.abs() / std::f64::consts::SQRT_2;
    let t = 1. / (1. + 0.3275911 * z);
    let e = t * (0.254829592 + t * (-0.284496736 + t * (1.421413741 + t * (-1.453152027 + t * 1.061405429))));
    let half = 0.5 * e * (-z * z).exp();
    if x >= 0. { 1. - half } else { half }
}
fn d1(f: f64, k: f64, t: f64, v: f64) -> f64 {
    ((f / k).ln() + v * v * t / 2.) / (v * t.sqrt())
}
pub fn price(f: f64, k: f64, t: f64, v: f64, call: bool) -> f64 {
    let a = d1(f, k, t, v);
    let c = f * cdf(a) - k * cdf(a - v * t.sqrt());
    if call { c } else { c - f + k }
}
pub fn delta(f: f64, k: f64, t: f64, v: f64, call: bool) -> f64 {
    let n = cdf(d1(f, k, t, v));
    if call { n } else { n - 1. }
}
/// None when the price holds no time value, as with a stale deep option.
pub fn iv(p: f64, f: f64, k: f64, t: f64, call: bool) -> Option<f64> {
    let inside = if call { f - k } else { k - f }.max(0.);
    if !(p > inside + 0.01 && t > 0. && f > 0.) {
        return None;
    }
    let (mut a, mut b) = (0.01, 4.);
    if price(f, k, t, b, call) < p || price(f, k, t, a, call) > p {
        return None;
    }
    for _ in 0..40 {
        let m = (a + b) / 2.;
        if price(f, k, t, m, call) < p { a = m } else { b = m }
    }
    Some((a + b) / 2.)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip() {
        let (f, t) = (26000., 3. / 365.);
        for (k, call) in [(26000., true), (26300., true), (25700., false), (26200., false)] {
            let p = price(f, k, t, 0.13, call);
            assert!((iv(p, f, k, t, call).unwrap() - 0.13).abs() < 1e-4);
        }
        // Put-call parity, and the two deltas are one apart.
        assert!((price(f, 26100., t, 0.13, true) - price(f, 26100., t, 0.13, false) - (f - 26100.)).abs() < 1e-6);
        assert!((delta(f, 26100., t, 0.13, true) - delta(f, 26100., t, 0.13, false) - 1.).abs() < 1e-9);
        assert!((delta(f, f, t, 0.13, true) - 0.5).abs() < 0.01);
        assert_eq!(iv(90., 26000., 25900., t, true), None);
    }
}
