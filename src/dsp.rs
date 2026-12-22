//! Footstep-emphasis DSP chain (native port of the tested Python chain).
//!
//! Stereo blocks include their L/R state, scaled to the output sample rate:
//!
//!     HPF (wind / rumble cut)
//!       -> two parallel band-pass "footstep" boosts (950 Hz, 2450 Hz)
//!       -> attack/transient booster gated by a slow level guard + gentle compressor
//!       -> vehicle/plane ducking driven by 30-120 Hz energy
//!       -> master volume -> linked limiter
//!
//! Filter coefficient formulas are the RBJ cookbook ones. The HPF and the
//! 30-120 Hz band-pass match SciPy's Butterworth designs used by the original
//! Python implementation to floating-point precision.
use crate::params::Params;
use std::f64::consts::PI;

pub const BAND1_F0: f64 = 950.0;
pub const BAND1_Q: f64 = 0.80;
pub const BAND2_F0: f64 = 2450.0;
pub const BAND2_Q: f64 = 0.85;
pub const LOW_BAND_HZ: (f64, f64) = (30.0, 120.0);
pub const FAST_TAU: f64 = 0.003;
pub const SLOW_TAU: f64 = 0.060;
pub const TRANS_THRESHOLD: f64 = 1.12;
pub const TRANS_SLOPE: f64 = 1.15;
pub const TRANS_HOLD_TAU: f64 = 0.035;
pub const GUARD_LEVEL: f64 = 0.30;
pub const GUARD_RANGE: f64 = 0.22;
pub const COMP_EXP: f64 = 0.35;
pub const DUCK_ATTACK_TAU: f64 = 0.20;
pub const DUCK_RELEASE_TAU: f64 = 0.90;
pub const LIMIT_CEILING: f64 = 0.94;
pub const DEFAULT_FS: f64 = 48000.0;
pub const Q_BUTTER: f64 = std::f64::consts::FRAC_1_SQRT_2;

#[inline]
pub fn db_to_lin(db: f64) -> f64 {
    10.0_f64.powf(db / 20.0)
}

#[inline]
pub fn lin_to_db(v: f64) -> f64 {
    20.0 * v.max(1e-9).log10()
}

/// Raw per-block metering values (same meaning as the Python processor dict).
#[derive(Clone, Copy, Debug, Default)]
pub struct RawMetrics {
    pub in_peak: f64,
    pub in_rms: f64,
    pub out_peak: f64,
    pub out_rms: f64,
    pub low_db: f64,
    pub duck: f64,
    pub eff: f64,
    pub boost_db: f64,
    pub cue: f64,
}

#[derive(Clone, Copy, Debug, Default)]
struct Coeffs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl Coeffs {
    fn hpf(fs: f64, f0: f64, q: f64) -> Self {
        let w0 = 2.0 * PI * f0 / fs;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha;
        let b0 = (1.0 + cos) * 0.5 / a0;
        Self {
            b0,
            b1: -(1.0 + cos) / a0,
            b2: b0,
            a1: -2.0 * cos / a0,
            a2: (1.0 - alpha) / a0,
        }
    }

    /// RBJ constant 0 dB peak-gain band-pass.
    fn bandpass(fs: f64, f0: f64, q: f64) -> Self {
        let w0 = 2.0 * PI * f0 / fs;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: alpha / a0,
            b1: 0.0,
            b2: -alpha / a0,
            a1: -2.0 * cos / a0,
            a2: (1.0 - alpha) / a0,
        }
    }
}

/// Stereo direct-form-II-transposed biquad with continuous state.
#[derive(Clone, Debug)]
struct Biquad {
    c: Coeffs,
    z1: [f64; 2],
    z2: [f64; 2],
}

impl Biquad {
    fn new(c: Coeffs) -> Self {
        Self {
            c,
            z1: [0.0; 2],
            z2: [0.0; 2],
        }
    }

    fn reset(&mut self) {
        self.z1 = [0.0; 2];
        self.z2 = [0.0; 2];
    }

    fn process_stereo(&mut self, l: &[f64], r: &[f64]) -> (Vec<f64>, Vec<f64>) {
        let n = l.len().min(r.len());
        let c = self.c;
        let mut ol = Vec::with_capacity(n);
        let mut or = Vec::with_capacity(n);
        let (mut z1l, mut z2l) = (self.z1[0], self.z2[0]);
        for &x in &l[..n] {
            let y = c.b0 * x + z1l;
            z1l = c.b1 * x - c.a1 * y + z2l;
            z2l = c.b2 * x - c.a2 * y;
            ol.push(y);
        }
        let (mut z1r, mut z2r) = (self.z1[1], self.z2[1]);
        for &x in &r[..n] {
            let y = c.b0 * x + z1r;
            z1r = c.b1 * x - c.a1 * y + z2r;
            z2r = c.b2 * x - c.a2 * y;
            or.push(y);
        }
        self.z1 = [z1l, z1r];
        self.z2 = [z2l, z2r];
        (ol, or)
    }
}

/// One-pole exponential envelope follower, continuous across blocks.
#[derive(Clone, Debug)]
struct Envelope {
    a: f64,
    y: f64,
}

impl Envelope {
    fn new(fs: f64, tau: f64) -> Self {
        Self {
            a: 1.0 - (-1.0 / (tau * fs)).exp(),
            y: 0.0,
        }
    }

    fn reset(&mut self) {
        self.y = 0.0;
    }

    fn process(&mut self, x: &[f64]) -> Vec<f64> {
        let a = self.a;
        let keep = 1.0 - a;
        let mut y = self.y;
        let mut out = Vec::with_capacity(x.len());
        for &v in x {
            y = a * v + keep * y;
            out.push(y);
        }
        self.y = y;
        out
    }
}

/// Instant-attack, exponential-release peak follower.
#[derive(Clone, Debug)]
struct PeakHold {
    decay: f64,
    state: f64,
}

impl PeakHold {
    fn new(fs: f64, tau: f64) -> Self {
        Self {
            decay: (-1.0 / (tau * fs)).exp(),
            state: 0.0,
        }
    }

    fn reset(&mut self) {
        self.state = 0.0;
    }

    fn process(&mut self, raw: &[f64]) -> Vec<f64> {
        let mut state = self.state;
        let decay = self.decay;
        let mut out = Vec::with_capacity(raw.len());
        for &v in raw {
            state = v.max(state * decay);
            out.push(state);
        }
        self.state = state;
        out
    }
}

/// Minimal complex number helper for the Butterworth band-pass design.
#[derive(Clone, Copy, Debug)]
struct Cx {
    re: f64,
    im: f64,
}

impl Cx {
    fn new(re: f64, im: f64) -> Self {
        Self { re, im }
    }
    fn add(self, o: Self) -> Self {
        Self::new(self.re + o.re, self.im + o.im)
    }
    fn sub(self, o: Self) -> Self {
        Self::new(self.re - o.re, self.im - o.im)
    }
    fn mul(self, o: Self) -> Self {
        Self::new(
            self.re * o.re - self.im * o.im,
            self.re * o.im + self.im * o.re,
        )
    }
    fn div(self, o: Self) -> Self {
        let d = o.re * o.re + o.im * o.im;
        Self::new(
            (self.re * o.re + self.im * o.im) / d,
            (self.im * o.re - self.re * o.im) / d,
        )
    }
    fn scale(self, k: f64) -> Self {
        Self::new(self.re * k, self.im * k)
    }
    fn abs(self) -> f64 {
        self.re.hypot(self.im)
    }
    fn sqrt(self) -> Self {
        let r = self.abs();
        let re = ((r + self.re) * 0.5).max(0.0).sqrt();
        let im = ((r - self.re) * 0.5).max(0.0).sqrt();
        Self::new(re, if self.im < 0.0 { -im } else { im })
    }
}

/// Exact second-order-section design matching
/// `scipy.signal.butter(2, [30, 120], btype="bandpass", fs=fs, output="sos")`:
/// prewarped analog Butterworth band-pass prototype mapped through the
/// bilinear transform and normalized for unity gain at the 60 Hz center.
/// Returns (section with zeros at z=-1, section with zeros at z=+1).
fn low_bandpass_sections(fs: f64) -> (Coeffs, Coeffs) {
    let w1 = 2.0 * fs * (PI * LOW_BAND_HZ.0 / fs).tan();
    let w2 = 2.0 * fs * (PI * LOW_BAND_HZ.1 / fs).tan();
    let wo = (w1 * w2).sqrt();
    let bw = w2 - w1;
    let fs2 = Cx::new(2.0 * fs, 0.0);
    let one = Cx::new(1.0, 0.0);
    let q = Q_BUTTER;
    let mut poles: Vec<Cx> = Vec::with_capacity(4);
    for &sign in &[1.0_f64, -1.0_f64] {
        // N=2 Butterworth low-pass prototype poles: -q +/- j q.
        let p = Cx::new(-q, sign * q);
        let bp = p.scale(bw);
        let disc = bp.mul(bp).sub(Cx::new(4.0 * wo * wo, 0.0)).sqrt();
        for root in [bp.add(disc).scale(0.5), bp.sub(disc).scale(0.5)] {
            let r = root.div(fs2);
            // Bilinear transform: z = (1 + s/(2 fs)) / (1 - s/(2 fs)).
            let z = one.add(r).div(one.sub(r));
            poles.push(z);
        }
    }
    // Pair conjugate poles and build second-order denominators.
    let mut pairs: Vec<(f64, f64, f64)> = Vec::new(); // (Re z, a1, a2)
    let mut used = [false; 4];
    for i in 0..4 {
        if used[i] {
            continue;
        }
        let z = poles[i];
        let mut best = i;
        let mut best_d = f64::INFINITY;
        for (j, p) in poles.iter().enumerate() {
            if j == i || used[j] {
                continue;
            }
            let d = (p.re - z.re).hypot(p.im + z.im);
            if d < best_d {
                best_d = d;
                best = j;
            }
        }
        used[i] = true;
        used[best] = true;
        pairs.push((z.re, -2.0 * z.re, z.re * z.re + z.im * z.im));
    }
    pairs.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let (_, a1a, a2a) = pairs[0]; // poles closer to +1, zeros at +1
    let (_, a1b, a2b) = pairs[1]; // poles closer to 0, zeros at -1
    let f0 = (LOW_BAND_HZ.0 * LOW_BAND_HZ.1).sqrt();
    let w0 = 2.0 * PI * f0 / fs;
    let (sw, cw) = w0.sin_cos();
    let (s2, c2) = (2.0 * w0).sin_cos();
    let mag = |a1: f64, a2: f64| -> f64 {
        let re = 1.0 + a1 * cw + a2 * c2;
        let im = -a1 * sw - a2 * s2;
        re.hypot(im)
    };
    let k = mag(a1a, a2a) * mag(a1b, a2b) / (4.0 * sw * sw);
    let sec_b = Coeffs {
        b0: k,
        b1: 2.0 * k,
        b2: k,
        a1: a1b,
        a2: a2b,
    };
    let sec_a = Coeffs {
        b0: 1.0,
        b1: -2.0,
        b2: 1.0,
        a1: a1a,
        a2: a2a,
    };
    (sec_b, sec_a)
}

/// 30-120 Hz vehicle/plane rumble detector (Butterworth band-pass, order 2).
#[derive(Clone, Debug)]
struct LowBandPass {
    first: Biquad,
    second: Biquad,
}

impl LowBandPass {
    fn new(fs: f64) -> Self {
        let (b, a) = low_bandpass_sections(fs);
        Self {
            first: Biquad::new(b),
            second: Biquad::new(a),
        }
    }
    fn reset(&mut self) {
        self.first.reset();
        self.second.reset();
    }
    fn process_stereo(&mut self, l: &[f64], r: &[f64]) -> (Vec<f64>, Vec<f64>) {
        let (l1, r1) = self.first.process_stereo(l, r);
        self.second.process_stereo(&l1, &r1)
    }
}

// Linked lookahead limiter. Hold the peak for a full attack window and
// average the gain over that window, so both channels reach the safe gain
// before the delayed peak arrives. The release tracks the device rate.
#[derive(Clone)]
struct PeakControl {
    queue: std::collections::VecDeque<(usize,f64)>,
    delay: Vec<(f64,f64,f64)>,
    count: usize,
    target: f64,
    gain: f64,
    release: f64,
}
impl PeakControl {
    fn new(fs:f64)->Self {
        Self {queue:Default::default(),delay:vec![(0.,0.,1.);(fs*0.002).round().max(1.) as usize],
              count:0,target:1.,gain:1.,release:1.-(-1./(fs*0.095)).exp()}
    }
    fn tick(&mut self,l:f64,r:f64,enabled:bool)->(f64,f64){
        let n=self.delay.len();
        let peak=l.abs().max(r.abs());
        while self.queue.back().is_some_and(|x| x.1<=peak){self.queue.pop_back();}
        self.queue.push_back((self.count,peak));
        while self.queue.front().is_some_and(|x| x.0+n<self.count){self.queue.pop_front();}
        let ceiling=LIMIT_CEILING;
        let bound=ceiling/self.queue[0].1.max(ceiling);
        self.target=(self.target+(1.-self.target)*self.release).min(bound);
        let slot=self.count%n;
        let (a,b,old)=self.delay[slot];
        self.delay[slot]=(l,r,self.target);
        self.count+=1;
        self.gain+=(self.target-old)/n as f64;
        let g=if enabled {self.gain.clamp(0.,1.)} else {1.};
        (a*g,b*g)
    }
}

/// Live chain for the "enhanced" route. Band boost fades out as the game gets
/// louder, so voices and gunfire are not pushed into the limiter.
pub struct Enhancer {
    fs: f64,
    corner: f64,
    fast: f64,
    slow: f64,
    lift: f64,
    second: f64,
    reduction: f64,
    hpf: Biquad,
    low_bp: LowBandPass,
    band1: Biquad,
    band2: Biquad,
    limiter: PeakControl,
    env: f64,
    attack: f64,
    release: f64,
    duck: f64,
    mix: f64,
}

/// Levels (dBFS, linked peak) for the boost fade and the loud-sound cut.
const LIFT_FULL_DB: f64 = -30.0;
const LIFT_NONE_DB: f64 = -14.0;
const CUT_ABOVE_DB: f64 = -18.0;

#[derive(Clone, Copy, Debug, Default)]
pub struct Meter {
    pub in_peak: f64,
    pub in_rms: f64,
    pub out_peak: f64,
    pub out_rms: f64,
    pub lift_db: f64,
    pub cut_db: f64,
}

impl Enhancer {
    pub fn new(fs: f64) -> Self {
        Self {
            fs, corner:60., fast:0.,slow:0.,lift:0.,second:0.,reduction:0.,
            hpf: Biquad::new(Coeffs::hpf(fs, 60.0, Q_BUTTER)),
            low_bp: LowBandPass::new(fs),
            band1: Biquad::new(Coeffs::bandpass(fs, BAND1_F0, BAND1_Q)),
            band2: Biquad::new(Coeffs::bandpass(fs, BAND2_F0, BAND2_Q)),
            limiter: PeakControl::new(fs),
            env: 0.0,
            attack: 1.0 - (-1.0 / (0.001 * fs)).exp(),
            release: 1.0 - (-1.0 / (0.150 * fs)).exp(),
            duck: 0.0,
            // Smooths Power on/off over about 20 ms to avoid clicks.
            mix: 0.0,
        }
    }

    /// `input` and `out` are interleaved stereo at the construction rate.
    pub fn process(&mut self, input: &[f32], p: &Params, out: &mut Vec<f32>) -> Meter {
        out.clear();
        let mut m = Meter::default();
        let n = input.len() / 2;
        if n == 0 {
            return m;
        }
        // Keep lookahead latency constant during A/B bypass. Skip EQ math.
        if self.mix==0. && (!p.power || p.intensity<=0.) {
            let input_slice=input;let mut input=0.;let mut output=0.;
            for pair in input_slice.chunks_exact(2){
                let (a,b)=(pair[0] as f64,pair[1] as f64);
                let (l,r)=self.limiter.tick(a,b,false);
                out.extend_from_slice(&[l as f32,r as f32]);
                input+=a*a+b*b;output+=l*l+r*r;
                m.in_peak=m.in_peak.max(a.abs()).max(b.abs());
                m.out_peak=m.out_peak.max(l.abs()).max(r.abs());
            }
            m.in_rms=(input/(n*2) as f64).sqrt();
            m.out_rms=(output/(n*2) as f64).sqrt();
            return m
        }
        let fs=self.fs;
        let corner=self.corner+(p.hpf_hz-self.corner)*(1.-(-(n as f64)/(0.024*fs)).exp());
        if (corner-self.corner).abs()>0.001 {
            self.corner=corner;
            self.hpf.c=Coeffs::hpf(fs,corner,Q_BUTTER);
        }
        let fast_a=1.-(-1./(0.003*fs)).exp();
        let slow_a=1.-(-1./(0.055*fs)).exp();
        let smooth=1.-(-1./(0.004*fs)).exp();
        let amount=((p.band1_gain_db-2.)/5.5).clamp(0.,1.);
        let slope=0.24+0.55*amount;
        let threshold=CUT_ABOVE_DB+3.-6.*amount;
        let on = p.power && p.intensity > 0.0;
        let strength = p.intensity.clamp(0.0, 1.0);

        // Sustained rumble (vehicles, plane), measured once per packet.
        let (mut sum, mut low) = (0.0, 0.0);
        for frame in input.chunks_exact(2) {
            for (ch, x) in frame.iter().enumerate() {
                let x = *x as f64;
                sum += x * x;
                let y = self.low_bp.first.tick_channel(ch, x);
                let y = self.low_bp.second.tick_channel(ch, y);
                low += y * y;
            }
        }
        let rms = (sum / (2 * n) as f64).sqrt();
        let bass = (low / (2 * n) as f64).sqrt();
        let dominance = ((bass / (rms + 1e-9) - 0.46) / 0.25).clamp(0.0, 1.0);
        let target = if p.duck_enabled {
            dominance * ((lin_to_db(bass) - p.duck_threshold_db + 4.0) / 4.0).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let tau = if target > self.duck { DUCK_ATTACK_TAU } else { DUCK_RELEASE_TAU };
        self.duck += (target - self.duck) * (1.0 - (-(n as f64 / fs) / tau).exp());

        let step = 1.0 / (0.020 * fs);
        let mut out_sum = 0.0;
        for frame in input.chunks_exact(2) {
            let dry = [frame[0] as f64, frame[1] as f64];
            let peak = dry[0].abs().max(dry[1].abs());
            let a = if peak > self.env { self.attack } else { self.release };
            self.env += (peak - self.env) * a;
            let level = lin_to_db(self.env);
            let mut high=[0.;2];let mut body=[0.;2];let mut detail=[0.;2];
            let mut band_peak=0_f64;
            for ch in 0..2 {
                high[ch]=self.hpf.tick_channel(ch,dry[ch]);
                body[ch]=self.band1.tick_channel(ch,high[ch]);
                detail[ch]=self.band2.tick_channel(ch,high[ch]);
                band_peak=band_peak.max(body[ch].abs()).max(detail[ch].abs());
            }
            // One linked detector preserves stereo direction. A bass-heavy mix
            // should not entirely mask a quiet attack in the two cue bands.
            self.fast+=fast_a*(band_peak-self.fast);
            self.slow+=slow_a*(self.fast-self.slow);
            let relative=((self.fast-self.slow)/(self.slow+0.002)).clamp(0.,1.);
            let cue_level=lin_to_db(self.fast*1.55);
            let fade=((LIFT_NONE_DB+amount*5.-cue_level)/(LIFT_NONE_DB+amount*5.-LIFT_FULL_DB)).clamp(0.,1.);
            let gate=((cue_level+66.)/8.).clamp(0.,1.);
            let guard=((-3.-level)/10.).clamp(0.,1.);
            let k=strength*fade*gate*guard*(1.-0.55*self.duck);
            let attack=p.transient_gain_db*relative*0.45;
            let target1=((p.band1_gain_db*(0.78+0.38*amount)+attack)*k).min(10.);
            let target2=((p.band2_gain_db*(0.78+0.38*amount)+attack)*k).min(10.);
            let max_cut=-p.duck_reduction_db;
            let loud=((level-threshold).max(0.)*slope).min(max_cut);
            let target_cut=strength*loud.max(max_cut*self.duck);
            self.reduction+=smooth*(target_cut-self.reduction);
            self.lift+=smooth*(target1-self.lift);
            self.second+=smooth*(target2-self.second);
            let g1=db_to_lin(self.lift)-1.;
            let g2=db_to_lin(self.second)-1.;
            let gain=db_to_lin(-self.reduction);
            self.mix=(self.mix+if on{step}else{-step}).clamp(0.,1.);
            let mut y=[0.;2];
            for ch in 0..2 {
                let wet=(high[ch]+g1*body[ch]+g2*detail[ch])*gain;
                y[ch]=dry[ch]+(wet-dry[ch])*self.mix;
            }
            let (l, r) = self.limiter.tick(y[0], y[1], self.mix > 0.0);
            out.push(l as f32);
            out.push(r as f32);
            m.in_peak = m.in_peak.max(peak);
            m.out_peak = m.out_peak.max(l.abs()).max(r.abs());
            out_sum += l * l + r * r;
            if on {
                m.lift_db = m.lift_db.max(self.lift.max(self.second));
                m.cut_db = m.cut_db.max(self.reduction);
            }
        }
        m.in_rms = rms;
        m.out_rms = (out_sum / (2 * n) as f64).sqrt();
        m
    }
}

#[cfg(test)]
mod enhancer_tests {
    use super::*;
    fn tone(freq: f64, amp: f64, right: f64) -> Vec<f32> {
        (0..48000)
            .flat_map(|i| {
                let x = amp * (2.0 * PI * freq * i as f64 / 48000.0).sin();
                [x as f32, (x * right) as f32]
            })
            .collect()
    }
    fn run(x: &[f32], p: &Params) -> Vec<f32> {
        let mut e = Enhancer::new(48000.0);
        let (mut all, mut out) = (Vec::new(), Vec::new());
        for block in x.chunks(960) {
            e.process(block, p, &mut out);
            all.extend_from_slice(&out);
        }
        all
    }
    fn gain_db(y: &[f32], x: &[f32]) -> f64 {
        let e = |v: &[f32]| v[48000..].iter().map(|&s| (s as f64).powi(2)).sum::<f64>();
        10.0 * (e(y) / e(x)).log10()
    }
    fn balanced() -> Params {
        let mut p = Params::default();
        p.apply_preset("balanced").unwrap();
        p
    }
    #[test]
    fn compare_profiles() {
        for f in [950.,2450.] {
            for a in [0.015,0.1,0.25,0.5] {
                let x=tone(f,a,1.);
                let [sub,bal,agg]=["subtle","balanced","aggressive"].map(|name|{
                    let mut p=balanced();p.apply_preset(name).unwrap();
                    gain_db(&run(&x,&p),&x)
                });
                println!("profile {f} {a} {sub:+.2} {bal:+.2} {agg:+.2}");
                if a<=0.1 {assert!(bal>sub+1. && agg>bal+1.)}
                else {assert!(bal<sub-0.6 && agg<bal-0.6)}
            }
        }
    }
    #[test]
    fn transient_and_cutoff_are_live() {
        let x=tone(950.,0.012,1.);
        let mut p=balanced();let y=run(&x,&p);p.transient_gain_db=0.;
        let plain=run(&x,&p);
        assert!(plain[..4800].iter().zip(&y).any(|(a,b)|(a-b).abs()>0.0002));
        let low=tone(90.,0.03,1.);
        p.duck_enabled=false;p.hpf_hz=70.;
        let base=gain_db(&run(&low,&p),&low);p.hpf_hz=160.;
        assert!(gain_db(&run(&low,&p),&low)<base-5.);
    }
    #[test]
    fn quiet_steps_rise_and_loud_sounds_fall() {
        for f in [950.0, 2450.0] {
            let quiet = tone(f, 0.015, 1.0);
            let loud = tone(f, 0.5, 1.0);
            let up = gain_db(&run(&quiet, &balanced()), &quiet);
            let down = gain_db(&run(&loud, &balanced()), &loud);
            println!("{f} Hz: quiet {up:+.1} dB, loud {down:+.1} dB");
            assert!(up > 3.0 && down < -2.0);
        }
    }
    #[test]
    fn never_exceeds_ceiling() {
        let x = tone(950.0, 1.0, -1.0);
        let mut p = balanced();
        p.apply_preset("aggressive").unwrap();
        assert!(run(&x, &p).iter().all(|v| v.abs() <= 0.9401));
    }
    #[test]
    fn low_distortion_on_a_steady_tone() {
        let y = run(&tone(1000.0, 0.08, 1.0), &balanced());
        let v: Vec<f64> = y[48000..].iter().step_by(2).map(|&s| s as f64).collect();
        let (mut re, mut im) = (0.0, 0.0);
        for (i, s) in v.iter().enumerate() {
            let w = 2.0 * PI * 1000.0 * i as f64 / 48000.0;
            re += s * w.cos();
            im += s * w.sin();
        }
        let (re, im) = (2.0 * re / v.len() as f64, 2.0 * im / v.len() as f64);
        let (mut err, mut all) = (0.0, 0.0);
        for (i, s) in v.iter().enumerate() {
            let w = 2.0 * PI * 1000.0 * i as f64 / 48000.0;
            err += (s - re * w.cos() - im * w.sin()).powi(2);
            all += s * s;
        }
        let db = 10.0 * (err / all).log10();
        println!("distortion and noise {db:.1} dB");
        assert!(db < -45.0);
    }
    #[test]
    fn left_right_balance_is_kept() {
        let y = run(&tone(2450.0, 0.02, 0.25), &balanced());
        for f in y[48000..].chunks_exact(2) {
            assert!((f[1] - 0.25 * f[0]).abs() < 1e-6);
        }
    }
    #[test]
    fn power_off_is_exact_passthrough() {
        let x = tone(500.0, 0.99, 0.5);
        let mut p = balanced();
        p.power = false;
        let y = run(&x, &p);
        assert_eq!(&y[192..], &x[..x.len() - 192]);
    }
}

/// Stateful stereo block processor. Call `configure()` when parameters change.
#[derive(Clone)]
pub struct FootstepProcessor {
    pub fs: f64,
    pub params: Params,
    hpf_hz: f64,
    hpf: Biquad,
    low_bp: LowBandPass,
    band1: Biquad,
    band2: Biquad,
    env_fast: Envelope,
    env_slow: Envelope,
    trans_hold: PeakHold,
    duck: f64,
    eff_s: f64,
    volume_s: f64,
    limiter: PeakControl,
    was_active: bool,
}

impl FootstepProcessor {
    pub fn new(fs: f64) -> Self {
        let params = Params::default();
        let hpf_hz = params.hpf_hz;
        Self {
            fs,
            hpf: Biquad::new(Coeffs::hpf(fs, hpf_hz, Q_BUTTER)),
            low_bp: LowBandPass::new(fs),
            band1: Biquad::new(Coeffs::bandpass(fs, BAND1_F0, BAND1_Q)),
            band2: Biquad::new(Coeffs::bandpass(fs, BAND2_F0, BAND2_Q)),
            env_fast: Envelope::new(fs, FAST_TAU),
            env_slow: Envelope::new(fs, SLOW_TAU),
            trans_hold: PeakHold::new(fs, TRANS_HOLD_TAU),
            params,
            hpf_hz,
            duck: 0.0,
            eff_s: 0.0,
            volume_s: 1.0,
            limiter: PeakControl::new(fs),
            was_active: false,
        }
    }

    pub fn configure(&mut self, params: &Params) {
        let new_hpf = params.hpf_hz.clamp(60.0, 300.0);
        if (new_hpf - self.hpf_hz).abs() > 0.05 {
            self.hpf_hz = new_hpf;
            // Cutoff changed: rebuild coefficients (fresh state), as in the
            // original processor. Gains and volumes glide smoothly.
            self.hpf = Biquad::new(Coeffs::hpf(self.fs, self.hpf_hz, Q_BUTTER));
        }
        self.params = params.clone();
    }

    pub fn reset(&mut self) {
        self.reset_dsp_state();
        self.low_bp.reset();
        self.duck = 0.0;
        self.eff_s = 0.0;
        self.volume_s = self.params.volume;
        self.limiter=PeakControl::new(self.fs);
        self.was_active = false;
    }

    fn reset_dsp_state(&mut self) {
        self.hpf.reset();
        self.band1.reset();
        self.band2.reset();
        self.env_fast.reset();
        self.env_slow.reset();
        self.trans_hold.reset();
    }

    /// Process interleaved stereo f32 frames at `fs`.
    /// Returns interleaved stereo f32 output and raw metrics.
    pub fn process(&mut self, input: &[f32], active: bool) -> (Vec<f32>, RawMetrics) {
        let n = input.len() / 2;
        let p = self.params.clone();
        if n == 0 {
            return (
                Vec::new(),
                RawMetrics {
                    low_db: -140.0,
                    duck: self.duck,
                    ..RawMetrics::default()
                },
            );
        }
        let dt = n as f64 / self.fs;

        let mut xl = Vec::with_capacity(n);
        let mut xr = Vec::with_capacity(n);
        let mut in_peak = 0.0_f64;
        let mut sum_sq = 0.0_f64;
        for i in 0..n {
            let l = input[2 * i] as f64;
            let r = input[2 * i + 1] as f64;
            xl.push(l);
            xr.push(r);
            in_peak = in_peak.max(l.abs()).max(r.abs());
            sum_sq += l * l + r * r;
        }
        let in_rms = (sum_sq / (2.0 * n as f64)).sqrt();

        // Vehicle / plane low-frequency detector runs even while bypassed.
        let (ll, lr) = self.low_bp.process_stereo(&xl, &xr);
        let mut low_sum = 0.0_f64;
        for i in 0..n {
            low_sum += ll[i] * ll[i] + lr[i] * lr[i];
        }
        let low_rms = (low_sum / (2.0 * n as f64)).sqrt();
        let low_db = lin_to_db(low_rms + 1e-9);
        let threshold = p.duck_threshold_db;
        // Prevent speech fundamentals leaking through the vehicle detector.
        let dominance = ((low_rms / (in_rms + 1e-9) - 0.46) / 0.25).clamp(0.,1.);
        let target = if p.duck_enabled {
            dominance * ((low_db - (threshold - 4.0)) / 4.0).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let tau = if target > self.duck {
            DUCK_ATTACK_TAU
        } else {
            DUCK_RELEASE_TAU
        };
        self.duck += (target - self.duck) * (1.0 - (-dt / tau).exp());

        // Glide master volume.
        self.volume_s += (p.volume - self.volume_s) * (1.0 - (-dt / 0.04).exp());
        let vol = self.volume_s;

        if !active || p.intensity == 0.0 {
            // Pass-through: volume + safety limiting only, no emphasis.
            self.was_active = false;
            self.eff_s += (0.0 - self.eff_s) * (1.0 - (-dt / 0.03).exp());
            self.reset_dsp_state();
            let mut yl = Vec::with_capacity(n);
            let mut yr = Vec::with_capacity(n);
            for i in 0..n {
                yl.push(xl[i] * vol);
                yr.push(xr[i] * vol);
            }
            let (out, out_peak, out_rms) = finalize(&mut self.limiter, &yl, &yr, p.limiter_enabled);
            return (
                out,
                RawMetrics {
                    in_peak,
                    in_rms,
                    out_peak,
                    out_rms,
                    low_db,
                    duck: self.duck,
                    eff: 0.0,
                    boost_db: 0.0,
                    cue: 0.,
                },
            );
        }

        if !self.was_active {
            self.reset_dsp_state();
            self.was_active = true;
        }

        // Effective strength: intensity scaled down while a vehicle is detected.
        let eff_target = p.intensity.clamp(0.0, 1.0) * (1.0 - 0.85 * self.duck);
        self.eff_s += (eff_target - self.eff_s) * (1.0 - (-dt / 0.03).exp());
        let eff = self.eff_s;

        // 1) Wind / rumble high-pass.
        let (x1l, x1r) = self.hpf.process_stereo(&xl, &xr);

        // 2) Footstep band emphasis (parallel band-pass additions).
        let (b1l, b1r) = self.band1.process_stereo(&x1l, &x1r);
        let (b2l, b2r) = self.band2.process_stereo(&x1l, &x1r);
        let g1 = db_to_lin(p.band1_gain_db * eff) - 1.0;
        let g2 = db_to_lin(p.band2_gain_db * eff) - 1.0;
        let mut x2l = Vec::with_capacity(n);
        let mut x2r = Vec::with_capacity(n);
        for i in 0..n {
            x2l.push(x1l[i] + g1 * b1l[i] + g2 * b2l[i]);
            x2r.push(x1r[i] + g1 * b1r[i] + g2 * b2r[i]);
        }

        // 3) Transient / attack booster with slow-level guard + gentle compressor.
        let mut linked = Vec::with_capacity(n);
        for i in 0..n {
            linked.push(x2l[i].abs().max(x2r[i].abs()));
        }
        let fast = self.env_fast.process(&linked);
        let slow = self.env_slow.process(&linked);
        let mut trans_raw = Vec::with_capacity(n);
        for i in 0..n {
            let ratio = fast[i] / (slow[i] + 1e-5);
            trans_raw.push(((ratio - TRANS_THRESHOLD).max(0.0) * TRANS_SLOPE).tanh());
        }
        let trans = self.trans_hold.process(&trans_raw);
        // Quiet mid-band attacks can be movement, speech or other effects.
        // Pool energy across channels without cancelling opposite-phase cues.
        let mid_energy: f64 = (0..n).map(|i| {
            b1l[i]*b1l[i]+b1r[i]*b1r[i]+b2l[i]*b2l[i]+b2r[i]*b2r[i]
        }).sum();
        let focus = ((mid_energy/(sum_sq+1e-12)-0.22)/0.55).clamp(0.,1.);
        let onset = trans.iter().copied().fold(0.0_f64,f64::max);
        let cue = focus * onset * ((lin_to_db(in_rms)+65.)/15.).clamp(0.,1.)
            * ((-13.-lin_to_db(in_peak))/10.).clamp(0.,1.);
        let t_lin = db_to_lin(p.transient_gain_db * eff) - 1.0;
        let duck_gain = db_to_lin(p.duck_reduction_db * self.duck);

        let mut yl = Vec::with_capacity(n);
        let mut yr = Vec::with_capacity(n);
        let mut max_boost = 0.0_f64;
        for i in 0..n {
            let guard = ((GUARD_LEVEL - slow[i]) / GUARD_RANGE).clamp(0.0, 1.0);
            let boost = t_lin * trans[i] * guard;
            if boost > max_boost {
                max_boost = boost;
            }
            let comp = if slow[i] > GUARD_LEVEL {
                (GUARD_LEVEL / slow[i].max(1e-9)).powf(COMP_EXP)
            } else {
                1.0
            };
            let comp = comp.max(0.5);
            let total_gain = (1.0 + boost) * comp * duck_gain * vol;
            yl.push(x2l[i] * total_gain);
            yr.push(x2r[i] * total_gain);
        }

        // 5) Soft limiter / safety clip.
        let (out, out_peak, out_rms) = finalize(&mut self.limiter, &yl, &yr, p.limiter_enabled);
        let boost_db = lin_to_db(1.0 + max_boost);
        (
            out,
            RawMetrics {
                in_peak,
                in_rms,
                out_peak,
                out_rms,
                low_db,
                duck: self.duck,
                eff,
                boost_db,
                cue,
            },
        )
    }
}

/// Apply limiter or hard safety clip, cast to interleaved f32 stereo and meter
/// the actual f32 output (matches the Python metering after float32 cast).
fn finalize(limiter:&mut PeakControl, yl: &[f64], yr: &[f64], limiter_enabled: bool) -> (Vec<f32>, f64, f64) {
    let n = yl.len().min(yr.len());
    let mut out = Vec::with_capacity(n * 2);
    let mut peak = 0.0_f64;
    let mut sum_sq = 0.0_f64;
    for i in 0..n {
        let (a,b)=limiter.tick(yl[i],yr[i],limiter_enabled);
        for &v in [a,b].iter() {
            let y = if limiter_enabled {
                v.clamp(-0.94,0.94)
            } else {
                v.clamp(-0.999, 0.999)
            } as f32;
            out.push(y);
            let yf = y as f64;
            peak = peak.max(yf.abs());
            sum_sq += yf * yf;
        }
    }
    let rms = if n > 0 {
        (sum_sq / (2.0 * n as f64)).sqrt()
    } else {
        0.0
    };
    (out, peak, rms)
}

/// Cached RBJ coefficients for Python/scipy parity tests and diagnostics.
#[allow(dead_code)]
pub fn bandpass_coeffs(fs: f64, f0: f64, q: f64) -> (Vec<f64>, Vec<f64>) {
    let c = Coeffs::bandpass(fs, f0, q);
    (vec![c.b0, c.b1, c.b2], vec![1.0, c.a1, c.a2])
}

/// Helper used by the unit tests for stable synthetic signal generation.
#[allow(dead_code)]
pub fn tests_band_energy(x: &[f32], freq: f64, fs: f64) -> f64 {
    let n = x.len();
    if n == 0 {
        return 0.0;
    }
    let w: Vec<f64> = (0..n)
        .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f64 / n as f64).cos())
        .collect();
    let wsum: f64 = w.iter().sum();
    let mut re = 0.0;
    let mut im = 0.0;
    for i in 0..n {
        let ang = -2.0 * PI * freq * i as f64 / fs;
        let (s, c) = ang.sin_cos();
        let v = x[i] as f64 * w[i];
        re += v * c;
        im += v * s;
    }
    (re * re + im * im).sqrt() / wsum * 2.0
}

/// Butterworth band-pass SOS coefficients for parity tests/diagnostics.
/// Returns ([b0,b1,b2] of the z=-1 section, [a1,a2] of its poles,
///          [a1,a2] of the z=+1 section's poles, K).
#[allow(dead_code)]
pub fn low_bandpass_debug(fs: f64) -> (Vec<f64>, Vec<f64>, Vec<f64>, f64) {
    let (b, a) = low_bandpass_sections(fs);
    (vec![b.b0, b.b1, b.b2], vec![1.0, b.a1, b.a2], vec![1.0, a.a1, a.a2], a.b0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::PRESETS;

    const TFS: f64 = 48000.0;
    const TBLOCK: usize = 480;

    #[test]
    fn limiter_ceiling_and_bypass() {
        let mut control=PeakControl::new(48000.);
        for k in 0..20000 {
            let v=if k==800 {10.} else {0.25};
            let (l,r)=control.tick(v,-v*0.3,true);
            assert!(l.abs()<=LIMIT_CEILING+1e-9);
            assert!((r+0.3*l).abs()<1e-9);
            if k==896 {assert!((l-LIMIT_CEILING).abs()<1e-8);}
            if k==300 {assert_eq!(l,0.25);}
        }
    }
    #[test]
    fn natural_preserves_body_and_zero_intensity(){
        let mut p=Params::default();
        let x=stereo(&tone(180.,0.18,1.,TFS));
        let (y,_)=process_signal(&x,&p,true,TFS);
        assert!(db_ratio(&y[48000..],&x[48000..]).abs()<0.6);
        p.intensity=0.;
        let (z,_)=process_signal(&x,&p,true,TFS);
        assert_eq!(&z[192..],&x[..x.len()-192]);
    }

    #[test]
    fn bandpass_coeff_formula_matches_properties() {
        let fs = 48000.0;
        let (b, a) = bandpass_coeffs(fs, 950.0, 0.80);
        // Constant 0 dB peak gain band-pass: b2 = -b0, a0 = 1.
        assert!((b[0] + b[2]).abs() < 1e-12);
        assert_eq!(a[0], 1.0);
    }

    #[test]
    fn low_bandpass_matches_scipy_sos() {
        // Values from scipy.signal.butter(2, [30, 120], btype="bandpass",
        // fs=48000, output="sos").
        let (b, a_neg, a_pos, k) = low_bandpass_debug(48000.0);
        assert!((b[0] - 3.4410777561222614e-05).abs() < 1e-16);
        assert!((b[1] - 2.0 * 3.4410777561222614e-05).abs() < 1e-16);
        assert!((b[2] - 3.4410777561222614e-05).abs() < 1e-16);
        assert!((a_neg[1] - -1.987295175815391).abs() < 1e-12);
        assert!((a_neg[2] - 0.987485004129565).abs() < 1e-12);
        assert!((a_pos[1] - -1.9959215367890613).abs() < 1e-12);
        assert!((a_pos[2] - 0.995941415410644).abs() < 1e-12);
        assert!((k - 1.0).abs() < 1e-15);
    }

    // ---- Ported end-to-end DSP chain tests (mirror tests/test_dsp.py) ----

    fn rms(x: &[f32]) -> f64 {
        if x.is_empty() {
            return 0.0;
        }
        let sum: f64 = x.iter().map(|&v| (v as f64) * (v as f64)).sum();
        (sum / x.len() as f64).sqrt()
    }

    fn tone(freq: f64, amp: f64, seconds: f64, fs: f64) -> Vec<f32> {
        let n = (seconds * fs) as usize;
        (0..n)
            .map(|i| (amp * (2.0 * PI * freq * i as f64 / fs).sin()) as f32)
            .collect()
    }

    fn stereo(x: &[f32]) -> Vec<f32> {
        let mut out = Vec::with_capacity(x.len() * 2);
        for &v in x {
            out.push(v);
            out.push(v);
        }
        out
    }

    fn left(x: &[f32]) -> Vec<f32> {
        x.chunks_exact(2).map(|c| c[0]).collect()
    }

    fn base_params() -> Params {
        let mut p = Params::default();
        p.apply_preset("balanced").unwrap();
        p.duck_enabled = false;
        p
    }

    fn process_signal(
        x: &[f32],
        params: &Params,
        active: bool,
        fs: f64,
    ) -> (Vec<f32>, Vec<RawMetrics>) {
        let mut proc = FootstepProcessor::new(fs);
        proc.configure(params);
        let total_frames = x.len() / 2;
        let mut y = vec![0.0_f32; total_frames * 2];
        let mut metrics = Vec::new();
        let mut i = 0;
        while i < total_frames {
            let end = (i + TBLOCK).min(total_frames);
            let (blk, m) = proc.process(&x[i * 2..end * 2], active);
            y[i * 2..i * 2 + blk.len()].copy_from_slice(&blk);
            metrics.push(m);
            i += TBLOCK;
        }
        (y, metrics)
    }

    fn db_ratio(out: &[f32], inp: &[f32]) -> f64 {
        lin_to_db(rms(out) / rms(inp).max(1e-12))
    }

    #[test]
    fn steady_band_gains() {
        for (f, expect) in [(950.0, 5.0), (2450.0, 4.5), (60.0, -13.5)] {
            let xs = stereo(&tone(f, 0.1, 2.0, TFS));
            let mut p = base_params();
            p.duck_threshold_db = -10.0;
            let (y, _) = process_signal(&xs, &p, true, TFS);
            let half = TFS as usize / 2;
            let g = db_ratio(&y[half * 2..], &xs[half * 2..]);
            println!("  {f:7.1} Hz sine: {g:+6.2} dB (expect ~{expect:+.1})");
            if f == 60.0 {
                assert!(g < -12.5, "60 Hz not attenuated enough: {g}");
            } else if f == 950.0 {
                assert!(g > 4.8 && g < 6.6, "950 Hz gain off: {g}");
            } else {
                assert!(g > 4.3 && g < 6.4, "2450 Hz gain off: {g}");
            }
        }
        // Intensity 0: band boosts off, HPF remains.
        let xs = stereo(&tone(950.0, 0.1, 1.5, TFS));
        let mut p = base_params();
        p.intensity = 0.0;
        p.duck_threshold_db = -10.0;
        let (y, _) = process_signal(&xs, &p, true, TFS);
        let half = TFS as usize / 2;
        let g = db_ratio(&y[half * 2..], &xs[half * 2..]);
        println!("  950 Hz sine, strength 0%: {g:+6.2} dB (expect ~0.0)");
        assert!(g.abs() < 1.0, "intensity 0 gain off: {g}");
    }

    #[test]
    fn bypass_and_limiter() {
        let xs = stereo(&tone(950.0, 0.2, 0.6, TFS));
        let mut p = base_params();
        p.duck_threshold_db = -10.0;
        let (y, _) = process_signal(&xs, &p, false, TFS);
        let err = y[192..]
            .iter()
            .zip(xs.iter())
            .map(|(a, b)| (*a - *b).abs())
            .fold(0.0_f32, f32::max);
        println!("  bypass max abs error: {err:.2e}");
        assert!(err < 1e-4);

        let loud = stereo(&tone(950.0, 1.2, 1.0, TFS));
        let mut p1 = base_params();
        p1.volume = 1.5;
        p1.limiter_enabled = true;
        let mut p0 = p1.clone();
        p0.limiter_enabled = false;
        let (y_lim, _) = process_signal(&loud, &p1, true, TFS);
        let (y_nolim, _) = process_signal(&loud, &p0, true, TFS);
        let pk_lim = y_lim.iter().fold(0.0_f32, |a, &v| a.max(v.abs()));
        let pk_nolim = y_nolim.iter().fold(0.0_f32, |a, &v| a.max(v.abs()));
        println!(
            "  limiter on peak={pk_lim:.4} (ceiling {LIMIT_CEILING}); off peak={pk_nolim:.4}"
        );
        assert!(pk_lim as f64 <= LIMIT_CEILING + 1e-4);
        assert!(pk_nolim as f64 <= 0.9991);
        assert!(y_lim.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn ducking() {
        // 950 Hz reference tone throughout, 60 Hz rumble from 1.5 s to 2.7 s.
        let mut x = tone(950.0, 0.06, 5.2, TFS);
        let rumble = tone(60.0, 0.16, 1.2, TFS);
        let start = TFS as usize * 3 / 2;
        for (i, v) in rumble.iter().enumerate() {
            x[start + i] += *v;
        }
        let xs = stereo(&x);
        let mut p = base_params();
        p.duck_enabled = true;
        p.duck_threshold_db = -32.0;
        let (y, metrics) = process_signal(&xs, &p, true, TFS);
        let fs = TFS as usize;
        let yl = left(&y);
        let seg = (fs / 4, fs * 3 / 4);
        let late = (fs * 3 / 2 + fs, fs * 3 / 2 + (1.15 * TFS) as usize);
        let g_ref = tests_band_energy(&yl[seg.0..seg.1], 950.0, TFS)
            / tests_band_energy(&x[seg.0..seg.1], 950.0, TFS);
        let g_dur = tests_band_energy(&yl[late.0..late.1], 950.0, TFS)
            / tests_band_energy(&x[late.0..late.1], 950.0, TFS);
        let change = lin_to_db(g_dur / g_ref);
        let max_duck = metrics.iter().map(|m| m.duck).fold(0.0_f64, f64::max);
        let low_during = metrics[fs * 3 / 2 / TBLOCK + 100].low_db;
        println!(
            "  950 Hz band gain: before={:+.2} dB, in rumble={:+.2} dB, change={:+.2} dB",
            lin_to_db(g_ref),
            lin_to_db(g_dur),
            change
        );
        println!("  duck state max={max_duck:.2} (expect 1.0); low_db during rumble={low_during:.1}");
        assert!(max_duck > 0.9);
        assert!(change > -14.0 && change < -7.0, "unexpected ducking change: {change}");
        // After rumble stops, ducking releases and the tone returns near its earlier gain.
        let tail = (x.len() - TFS as usize / 2, x.len());
        let g_tail = tests_band_energy(&yl[tail.0..tail.1], 950.0, TFS)
            / tests_band_energy(&x[tail.0..tail.1], 950.0, TFS);
        println!(
            "  950 Hz band gain after release: {:+.2} dB (pre-rumble {:+.2} dB)",
            lin_to_db(g_tail),
            lin_to_db(g_ref)
        );
        assert!(lin_to_db(g_tail) > lin_to_db(g_ref) - 2.0);
    }

    struct Rng(u64);
    impl Rng {
        fn next_u64(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }
        fn normal(&mut self) -> f64 {
            const SCALE: f64 = 1.0 / (1u64 << 53) as f64;
            let u1 = (((self.next_u64() >> 11) as f64) + 0.5) * SCALE;
            let u2 = (((self.next_u64() >> 11) as f64) + 0.5) * SCALE;
            (-2.0 * u1.ln()).sqrt() * (2.0 * PI * u2).cos()
        }
    }

    #[test]
    fn transient_boost() {
        let fs = TFS as usize;
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let n = fs * 2;
        let mut x = vec![0.0_f32; n];
        // Steady mid-band noise bed (low level).
        for i in 0..n {
            let t = i as f64 / TFS;
            x[i] = (0.02 * (2.0 * PI * 950.0 * t).sin() + 0.02 * (2.0 * PI * 2450.0 * t).sin())
                as f32;
        }
        // Three sharp footstep-like bursts: band-limited mid-band noise with a
        // 35 ms exponential decay (same recipe/intent as the Python test, using
        // deterministic tone clusters so no RNG quality is required).
        let starts = [fs / 2, fs, fs + fs / 2];
        let burst_len = (0.08 * TFS) as usize;
        let freqs = [820.0, 950.0, 1080.0, 1240.0, 2300.0, 2650.0, 2800.0];
        let phases: Vec<f64> = (0..freqs.len()).map(|_| rng.normal() * PI).collect();
        for &s in &starts {
            let mut noise: Vec<f64> = (0..burst_len)
                .map(|i| {
                    let t = i as f64 / TFS;
                    freqs
                        .iter()
                        .zip(phases.iter())
                        .map(|(f, ph)| (2.0 * PI * f * t + ph).sin())
                        .sum::<f64>()
                        / freqs.len() as f64
                })
                .collect();
            let peak = noise.iter().fold(0.0_f64, |a, v| a.max(v.abs()));
            let scale = 1.0 / peak.max(1e-6);
            for i in 0..burst_len {
                let env = (-(i as f64) / (0.012 * TFS)).exp();
                x[s + i] += (0.22 * env * noise[i] * scale) as f32;
                noise[i] = 0.0;
            }
        }
        let xs = stereo(&x);
        let mut p_off = base_params();
        p_off.transient_gain_db = 0.0;
        let mut p_on = base_params();
        p_on.transient_gain_db = 5.0;
        let (y_off, _) = process_signal(&xs, &p_off, true, TFS);
        let (y_on, m_on) = process_signal(&xs, &p_on, true, TFS);

        let burst_rms = |sig: &[f32], s: usize| -> f64 {
            let end = s + (0.035 * TFS) as usize;
            rms(&sig[s * 2..end * 2])
        };
        let mut ratios = Vec::new();
        for &s in &starts {
            ratios.push(lin_to_db(
                burst_rms(&y_on, s) / burst_rms(&y_off, s).max(1e-9),
            ));
        }
        let steady_s = fs / 2 - fs / 4;
        let steady_change = lin_to_db(
            burst_rms(&y_on, steady_s) / burst_rms(&y_off, steady_s).max(1e-9),
        );
        let max_boost = m_on.iter().map(|m| m.boost_db).fold(0.0_f64, f64::max);
        println!(
            "  burst energy change with transient punch 5 dB vs 0 dB: {}",
            ratios
                .iter()
                .map(|r| format!("{r:+.2} dB"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        println!("  steady bed change ~{steady_change:+.2} dB; max reported boost {max_boost:.1} dB");
        let max_ratio = ratios.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        assert!(max_ratio > 2.0, "transient boost not audible in burst energy");
        assert!(steady_change.abs() < 0.6, "transient boost should not lift steady beds");
        assert!(max_boost > 2.0);
    }

    #[test]
    fn loud_guard_and_compressor() {
        let xs = stereo(&tone(950.0, 0.65, 2.0, TFS));
        let mut p = base_params();
        p.transient_gain_db = 5.0;
        let (y, metrics) = process_signal(&xs, &p, true, TFS);
        let fs = TFS as usize;
        let g_late = db_ratio(&y[fs * 2..], &xs[fs * 2..]);
        let tail_boost = metrics[metrics.len() - 20..]
            .iter()
            .map(|m| m.boost_db)
            .fold(0.0_f64, f64::max);
        println!(
            "  loud steady tone output change after compressor: {g_late:+.2} dB (boost {tail_boost:.2} dB)"
        );
        assert!(g_late > 0.5 && g_late < 3.6, "sustained loud tone should be compressed: {g_late}");
        let peak = y.iter().fold(0.0_f32, |a, &v| a.max(v.abs()));
        assert!(peak as f64 <= LIMIT_CEILING + 1e-4);
        assert!(tail_boost < 1.0);
    }

    #[test]
    fn presets_all_boost_950hz() {
        for pr in PRESETS.iter() {
            let mut p = Params::default();
            p.apply_preset(pr.key).unwrap();
            assert_eq!(p.hpf_hz, pr.hpf_hz);
            assert_eq!(p.band1_gain_db, pr.band1_gain_db);
            assert_eq!(p.band2_gain_db, pr.band2_gain_db);
            assert_eq!(p.transient_gain_db, pr.transient_gain_db);
            assert_eq!(p.duck_reduction_db, pr.duck_reduction_db);
            let xs = stereo(&tone(950.0, 0.05, 1.0, TFS));
            let (y, _) = process_signal(&xs, &p, true, TFS);
            let half = TFS as usize / 2;
            let g = db_ratio(&y[half * 2..], &xs[half * 2..]);
            println!(
                "  preset {:10}: 950 Hz gain {g:+.2} dB (target band1 {:+.1} dB)",
                pr.key, pr.band1_gain_db
            );
            assert!(y.iter().all(|v| v.is_finite()));
            assert!(g > 2.0, "preset {} 950 Hz gain too low: {g}", pr.key);
        }
    }
}

impl Biquad {
    #[inline(always)]
    fn tick_channel(&mut self,ch:usize,x:f64)->f64 {
        let c=self.c;
        let y=c.b0*x+self.z1[ch];
        self.z1[ch]=c.b1*x-c.a1*y+self.z2[ch];
        self.z2[ch]=c.b2*x-c.a2*y;
        y
    }
}
impl FootstepProcessor {
    /// Direct mode needs detector values only. No synthesized output or heap buffers.
    pub fn analyze(&mut self,input:&[f32])->RawMetrics {
        let n=input.len()/2;
        if n==0{return RawMetrics::default()}
        let dt=n as f64/self.fs;
        let p=&self.params;
        let mut peak=0.0_f64;
        let (mut sum,mut low)=(0.,0.);
        for frame in input.chunks_exact(2){
            for (ch,x) in frame.iter().enumerate(){
                let x=*x as f64;
                peak=peak.max(x.abs());sum+=x*x;
                let y=self.low_bp.first.tick_channel(ch,x);
                let y=self.low_bp.second.tick_channel(ch,y);
                low+=y*y;
            }
        }
        let rms=(sum/(2*n) as f64).sqrt();
        let bass=(low/(2*n) as f64).sqrt();
        let low_db=lin_to_db(bass+1e-9);
        let dominance=((bass/(rms+1e-9)-0.46)/0.25).clamp(0.,1.);
        let target=if p.duck_enabled {dominance*((low_db-p.duck_threshold_db+4.)/4.).clamp(0.,1.)}else{0.};
        let tau=if target>self.duck{DUCK_ATTACK_TAU}else{DUCK_RELEASE_TAU};
        self.duck+=(target-self.duck)*(1.-(-dt/tau).exp());
        self.eff_s+=(p.intensity*(1.-0.85*self.duck)-self.eff_s)*(1.-(-dt/0.03).exp());
        let g1=db_to_lin(p.band1_gain_db*self.eff_s)-1.;
        let g2=db_to_lin(p.band2_gain_db*self.eff_s)-1.;
        let mut mid=0.;
        let mut onset=0.0_f64;
        let mut boost=0.0_f64;
        for frame in input.chunks_exact(2){
            let mut linked=0.0_f64;
            for (ch,x) in frame.iter().enumerate(){
                let h=self.hpf.tick_channel(ch,*x as f64);
                let a=self.band1.tick_channel(ch,h);
                let b=self.band2.tick_channel(ch,h);
                mid+=a*a+b*b;
                linked=linked.max((h+g1*a+g2*b).abs());
            }
            let f=&mut self.env_fast;
            let s=&mut self.env_slow;
            f.y=f.a*linked+(1.-f.a)*f.y;
            s.y=s.a*linked+(1.-s.a)*s.y;
            let rise=(f.y/(s.y+1e-5)-TRANS_THRESHOLD)*TRANS_SLOPE;
            let h=&mut self.trans_hold;
            h.state=(h.state*h.decay).max(if rise>0.{rise.tanh()}else{0.});
            onset=onset.max(h.state);
            boost=boost.max(h.state*((GUARD_LEVEL-s.y)/GUARD_RANGE).clamp(0.,1.));
        }
        let cue=((mid/(sum+1e-12)-0.22)/0.55).clamp(0.,1.)*onset*
            ((lin_to_db(rms)+65.)/15.).clamp(0.,1.)*((-13.-lin_to_db(peak))/10.).clamp(0.,1.);
        RawMetrics{in_peak:peak,in_rms:rms,low_db,duck:self.duck,eff:self.eff_s,cue,
            boost_db:lin_to_db(1.+boost*(db_to_lin(p.transient_gain_db*self.eff_s)-1.)), ..Default::default()}
    }
}
#[test]
fn detector_equivalence(){
    let mut a=FootstepProcessor::new(DEFAULT_FS);
    let mut b=FootstepProcessor::new(DEFAULT_FS);
    for key in ["balanced","natural","aggressive","subtle"]{
        let mut p=Params::default();p.apply_preset(key).unwrap();
        a.configure(&p);b.configure(&p);
        for k in 0..120{
            let x:Vec<f32>=(0..960).map(|i|((i+k*960) as f32*[0.004,0.065,0.154,0.0][k/30]).sin()*[0.01,0.7,0.05][k%3]).collect();
            let m=a.process(&x,true).1;
            let n=b.analyze(&x);
            for (v,w) in [(m.cue,n.cue),(m.in_peak,n.in_peak),(m.in_rms,n.in_rms),(m.boost_db,n.boost_db),(m.duck,n.duck),(m.low_db,n.low_db)]{
                assert!((v-w).abs()<1e-7,"{key} {k} {v} {w}");
            }
        }
    }
}
#[test]
#[ignore]
fn detector_bench(){
    let mut a=FootstepProcessor::new(DEFAULT_FS);
    let x:Vec<f32>=(0..960).map(|i|(i as f32*0.066).sin()*0.23).collect();
    for fast in [false,true,true,false] {
        let t=std::time::Instant::now();
        for _ in 0..10000{
            if fast{std::hint::black_box(a.analyze(&x));}else{std::hint::black_box(a.process(&x,true));}
        }
        println!("fast={fast} 100s stereo {:?}",t.elapsed());
    }
}
