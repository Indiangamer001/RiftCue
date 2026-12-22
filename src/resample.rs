//! WASAPI channel-layout downmix and streaming sample-rate conversion.
use std::f64::consts::PI;

/// Downmix interleaved `cap_ch`-channel f32 audio to interleaved stereo f32.
///
/// Channel order follows WAVEFORMATEXTENSIBLE: FL/FR pass through; center and
/// back/side pairs are folded at -3 dB; LFE (index 3) is ignored; extra channels
/// are folded at -6 dB to both. 0.70 headroom applies to the whole matrix.
pub fn downmix_to_stereo(input: &[f32], cap_ch: usize) -> Vec<f32> {
    assert!(cap_ch > 0, "capture device reports no input channels");
    let frames = input.len() / cap_ch;
    let mut out = Vec::with_capacity(frames * 2);
    if cap_ch == 1 {
        for &v in &input[..frames] {
            out.push(v);
            out.push(v);
        }
        return out;
    }
    if cap_ch == 2 {
        out.extend_from_slice(&input[..frames * 2]);
        return out;
    }
    let w = 0.70710678_f64;
    let mut g = vec![[0.0_f64; 2]; cap_ch];
    g[0][0] = 1.0;
    g[1][1] = 1.0;
    g[2] = [w, w];
    if cap_ch >= 6 {
        g[4] = [w, 0.0];
        g[5] = [0.0, w];
    }
    if cap_ch >= 8 {
        g[6] = [w, 0.0];
        g[7] = [0.0, w];
    }
    for row in g.iter_mut().skip(8) {
        *row = [0.5, 0.5];
    }
    for row in g.iter_mut() {
        row[0] *= 0.70;
        row[1] *= 0.70;
    }
    for f in 0..frames {
        let base = f * cap_ch;
        let (mut l, mut r) = (0.0_f64, 0.0_f64);
        for c in 0..cap_ch {
            let s = input[base + c] as f64;
            l += s * g[c][0];
            r += s * g[c][1];
        }
        out.push(l as f32);
        out.push(r as f32);
    }
    out
}

/// Modified Bessel function of the first kind, order 0 (power series).
fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0_f64;
    let mut term = 1.0_f64;
    let half = x * 0.5;
    for k in 1..50 {
        let t = half / k as f64;
        term *= t * t;
        sum += term;
        if term < 1e-18 * sum {
            break;
        }
    }
    sum
}

/// Kaiser-windowed sinc low-pass matching `scipy.signal.firwin(63, 1/factor,
/// window=("kaiser", 8.0))` (scale=True normalization).
fn firwin_lowpass(ntaps: usize, cutoff: f64, beta: f64) -> Vec<f64> {
    let mid = (ntaps - 1) as f64 / 2.0;
    let denom = bessel_i0(beta);
    let mut h = Vec::with_capacity(ntaps);
    for n in 0..ntaps {
        let m = n as f64 - mid;
        let r = m / mid;
        let arg = beta * (1.0 - r * r).max(0.0).sqrt();
        let win = bessel_i0(arg) / denom;
        let sinc_arg = cutoff * m;
        let sinc = if sinc_arg.abs() < 1e-12 {
            1.0
        } else {
            (PI * sinc_arg).sin() / (PI * sinc_arg)
        };
        h.push(cutoff * sinc * win);
    }
    let sum: f64 = h.iter().sum();
    if sum != 0.0 {
        for v in h.iter_mut() {
            *v /= sum;
        }
    }
    h
}

struct LinearResampler {
    step: f64,
    buf: Vec<f32>,
    t: f64,
    factor_info: String,
}

impl LinearResampler {
    fn new(in_rate: usize, out_rate: usize) -> Self {
        Self {
            step: in_rate as f64 / out_rate as f64,
            buf: Vec::new(),
            t: 0.0,
            factor_info: format!("{in_rate}->{out_rate} linear"),
        }
    }

    fn process(&mut self, x: &[f32]) -> Vec<f32> {
        if !x.is_empty() {
            self.buf.extend_from_slice(x);
        }
        let n = self.buf.len() / 2;
        let last = n as isize - 1;
        if (last as f64) < self.t {
            if n > 65536 {
                // Safety: never grow without bound if the ratio is degenerate.
                let keep_from = (n - 2) * 2;
                self.buf = self.buf[keep_from..].to_vec();
                self.t = 0.0;
            }
            return Vec::new();
        }
        let n_out = (((last as f64 - self.t) / self.step).floor() as isize + 1).max(1) as usize;
        let mut out = Vec::with_capacity(n_out * 2);
        let mut last_pos = self.t;
        for j in 0..n_out {
            let pos = self.t + j as f64 * self.step;
            last_pos = pos;
            let i0 = pos.floor() as usize;
            let frac = (pos - i0 as f64) as f32;
            let i1 = (i0 + 1).min(last as usize);
            let a = (i0 * 2).min(self.buf.len() - 2);
            let b = (i1 * 2).min(self.buf.len() - 2);
            out.push(self.buf[a] * (1.0 - frac) + self.buf[b] * frac);
            out.push(self.buf[a + 1] * (1.0 - frac) + self.buf[b + 1] * frac);
        }
        let used = (last_pos.floor() as usize).min(n - 1);
        self.t = last_pos + self.step - used as f64;
        self.buf = self.buf[used * 2..].to_vec();
        out
    }
}

enum Mode {
    Passthrough,
    Decimate {
        factor: usize,
        h: Vec<f64>,
        /// Per-channel transposed direct-form state, length = h.len() - 1.
        state: [Vec<f64>; 2],
        /// Leftover input frames (interleaved) not yet forming a full group.
        rem: Vec<f32>,
    },
    Linear(LinearResampler),
}

/// Streaming stereo resampler. Integer decimation uses a 63-tap Kaiser FIR;
/// other ratios use fractional linear interpolation. Equal rates pass through.
pub struct Resampler {
    mode: Mode,
    factor_info: String,
}

impl Resampler {
    pub fn new(in_rate: usize, out_rate: usize) -> Self {
        if in_rate == out_rate {
            return Self {
                mode: Mode::Passthrough,
                factor_info: format!("{in_rate}Hz"),
            };
        }
        let g = gcd(in_rate, out_rate);
        let up = out_rate / g;
        let down = in_rate / g;
        if up == 1 && down >= 1 {
            if down == 1 {
                return Self {
                    mode: Mode::Passthrough,
                    factor_info: format!("{in_rate}Hz"),
                };
            }
            let h = firwin_lowpass(63, 1.0 / down as f64, 8.0);
            let order = h.len() - 1;
            let info = format!("{in_rate}->{out_rate} /{down}");
            return Self {
                mode: Mode::Decimate {
                    factor: down,
                    h,
                    state: [vec![0.0; order], vec![0.0; order]],
                    rem: Vec::new(),
                },
                factor_info: info,
            };
        }
        let lin = LinearResampler::new(in_rate, out_rate);
        let info = lin.factor_info.clone();
        Self {
            mode: Mode::Linear(lin),
            factor_info: info,
        }
    }

    pub fn factor_info(&self) -> &str {
        &self.factor_info
    }

    /// Process interleaved stereo f32 frames at the input rate.
    pub fn process(&mut self, x: &[f32]) -> Vec<f32> {
        match &mut self.mode {
            Mode::Passthrough => x.to_vec(),
            Mode::Linear(lin) => lin.process(x),
            Mode::Decimate {
                factor,
                h,
                state,
                rem,
            } => {
                let factor = *factor;
                let mut input = Vec::with_capacity(rem.len() + x.len());
                input.extend_from_slice(rem);
                input.extend_from_slice(x);
                let frames_in = input.len() / 2;
                let take_frames = (frames_in / factor) * factor;
                *rem = input[take_frames * 2..].to_vec();
                if take_frames == 0 {
                    return Vec::new();
                }
                let n_out = take_frames / factor;
                let mut out_l = Vec::with_capacity(n_out);
                let mut out_r = Vec::with_capacity(n_out);
                let order = h.len() - 1;
                for ch in 0..2 {
                    let z = &mut state[ch];
                    for i in 0..take_frames {
                        let xi = input[2 * i + ch] as f64;
                        let y = h[0] * xi + z[0];
                        for k in 0..order - 1 {
                            z[k] = h[k + 1] * xi + z[k + 1];
                        }
                        z[order - 1] = h[order] * xi;
                        if i % factor == 0 {
                            if ch == 0 {
                                out_l.push(y as f32);
                            } else {
                                out_r.push(y as f32);
                            }
                        }
                    }
                }
                let mut out = Vec::with_capacity(n_out * 2);
                for i in 0..n_out {
                    out.push(out_l[i]);
                    out.push(out_r[i]);
                }
                out
            }
        }
    }
}

fn gcd(mut a: usize, mut b: usize) -> usize {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downmix_8ch_layout() {
        // FL=0.4, FR=0.2, FC=0.2, LFE=0.9, others 0.
        let mut x = vec![0.0_f32; 8];
        x[0] = 0.4;
        x[1] = 0.2;
        x[2] = 0.2;
        x[3] = 0.9;
        let st = downmix_to_stereo(&x, 8);
        let w = 0.7071;
        assert!((st[0] - (0.4 + 0.2 * w) * 0.7).abs() < 0.01);
        assert!((st[1] - (0.2 + 0.2 * w) * 0.7).abs() < 0.01);
    }

    #[test]
    fn downmix_mono_duplicates() {
        let x = [0.1_f32, 0.2, 0.3];
        let st = downmix_to_stereo(&x, 1);
        assert_eq!(st, vec![0.1, 0.1, 0.2, 0.2, 0.3, 0.3]);
    }

    #[test]
    fn downmix_stereo_copies() {
        let x = [0.1_f32, -0.2, 0.3, -0.4];
        assert_eq!(downmix_to_stereo(&x, 2), x.to_vec());
    }

    #[test]
    fn firwin_matches_known_center_tap() {
        let h = firwin_lowpass(63, 0.5, 8.0);
        assert!((h[31] - 0.4999999672451619).abs() < 1e-12);
        let sum: f64 = h.iter().sum();
        assert!((sum - 1.0).abs() < 1e-12);
    }

    fn rms(x: &[f32]) -> f64 {
        let sum: f64 = x.iter().map(|&v| (v as f64) * (v as f64)).sum();
        (sum / x.len() as f64).sqrt()
    }

    #[test]
    fn decimator_96k_to_48k_preserves_level() {
        let fs_in = 96000usize;
        let mut x = Vec::with_capacity(fs_in * 2);
        for i in 0..fs_in {
            let v = (0.25 * (2.0 * PI * 1000.0 * i as f64 / fs_in as f64).sin()) as f32;
            x.push(v);
            x.push(v);
        }
        let mut dec = Resampler::new(96000, 48000);
        assert_eq!(dec.factor_info(), "96000->48000 /2");
        let mut y = Vec::new();
        for i in (0..fs_in).step_by(960) {
            let end = (i + 960).min(fs_in);
            y.extend(dec.process(&x[i * 2..end * 2]));
        }
        let frames = y.len() / 2;
        assert!((frames as isize - (fs_in / 2) as isize).abs() <= 1);
        // Compare left channel from frame 2000 onward with input even frames.
        let yl: Vec<f32> = y.chunks_exact(2).map(|c| c[0]).collect();
        let xl: Vec<f32> = x.chunks_exact(2).map(|c| c[0]).collect();
        let xref: Vec<f32> = xl.iter().skip(4000).step_by(2).cloned().collect();
        let ratio_db = 20.0 * (rms(&yl[2000..]) / rms(&xref[2000..])).log10();
        println!(
            "  96k->48k frames: {frames} (expect {}); rms ratio {ratio_db:+.2} dB",
            fs_in / 2
        );
        assert!(ratio_db.abs() < 0.3);
    }

    #[test]
    fn linear_resampler_44k1_to_48k_count() {
        let n = 44100usize;
        let mut src = Vec::with_capacity(n * 2);
        for i in 0..n {
            let v = (0.3 * (2.0 * PI * 440.0 * i as f64 / 44100.0).sin()) as f32;
            src.push(v);
            src.push(v);
        }
        let mut lin = Resampler::new(44100, 48000);
        assert_eq!(lin.factor_info(), "44100->48000 linear");
        let mut out = Vec::new();
        for i in (0..n).step_by(441) {
            let end = (i + 441).min(n);
            out.extend(lin.process(&src[i * 2..end * 2]));
        }
        let frames = out.len() / 2;
        println!("  44.1k->48k frames: {frames} (expect ~48000)");
        assert!((frames as isize - 48000).abs() <= 5);
    }
}
