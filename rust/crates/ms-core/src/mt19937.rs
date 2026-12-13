//! Mersenne Twister MT19937 with CPython-compatible seeding
//! (`init_by_array` on the absolute seed value split into 32-bit words),
//! plus `random.random()`'s 53-bit resolution output.  This makes `rnd(n)`
//! produce byte-identical sequences to the Python interpreter.

pub struct Mt19937 {
    pub state: [u32; 624],
    idx: usize,
}

const MATRIX_A: u32 = 0x9908_b0df;
const UPPER: u32 = 0x8000_0000;
const LOWER: u32 = 0x7fff_ffff;

impl Mt19937 {
    pub fn new(seed: i64) -> Self {
        let mut mt = Mt19937 { state: [0; 624], idx: 625 };
        mt.init_genrand(19650218);
        let key = seed_words(seed);
        // CPython random_seed: init_by_array(key)
        let mut i = 1usize;
        let mut j = 0usize;
        let max = if key.len() > 624 { key.len() } else { 624 };
        let mut k = max;
        while k > 0 {
            let prev = mt.state[i - 1];
            let mixed = prev ^ (prev >> 30);
            mt.state[i] = (mt.state[i] ^ (mixed.wrapping_mul(1664525)))
                .wrapping_add(key[j])
                .wrapping_add(j as u32)
                & 0xffff_ffff;
            i += 1;
            j += 1;
            if i >= 624 {
                mt.state[0] = mt.state[623];
                i = 1;
            }
            if j >= key.len() {
                j = 0;
            }
            k -= 1;
        }
        let mut k = 623;
        while k > 0 {
            let prev = mt.state[i - 1];
            let mixed = prev ^ (prev >> 30);
            mt.state[i] = (mt.state[i] ^ (mixed.wrapping_mul(1566083941)))
                .wrapping_sub(i as u32)
                & 0xffff_ffff;
            i += 1;
            if i >= 624 {
                mt.state[0] = mt.state[623];
                i = 1;
            }
            k -= 1;
        }
        mt.state[0] = 0x8000_0000;
        mt
    }

    fn init_genrand(&mut self, s: u32) {
        self.state[0] = s;
        for i in 1..624 {
            let prev = self.state[i - 1];
            self.state[i] = (1812433253u32
                .wrapping_mul(prev ^ (prev >> 30))
                .wrapping_add(i as u32))
                & 0xffff_ffff;
        }
        self.idx = 624;
    }

    fn genrand_u32(&mut self) -> u32 {
        if self.idx >= 624 {
            self.twist();
        }
        let mut y = self.state[self.idx];
        self.idx += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^= y >> 18;
        y
    }

    fn twist(&mut self) {
        for i in 0..623 {
            let y = (self.state[i] & UPPER) | (self.state[i + 1] & LOWER);
            let src = if i + 397 < 624 { self.state[i + 397] } else { self.state[i - 227] };
            let mut next = src ^ (y >> 1);
            if y & 1 != 0 {
                next ^= MATRIX_A;
            }
            self.state[i] = next;
        }
        let y = (self.state[623] & UPPER) | (self.state[0] & LOWER);
        let mut next = self.state[226] ^ (y >> 1);
        if y & 1 != 0 {
            next ^= MATRIX_A;
        }
        self.state[623] = next;
        self.idx = 0;
    }

    /// CPython random_random(): two 32-bit draws, 53-bit resolution.
    pub fn random(&mut self) -> f64 {
        let a = self.genrand_u32() >> 5;
        let b = self.genrand_u32() >> 6;
        ((a as f64) * 67108864.0 + (b as f64)) / 9007199254740992.0
    }

    /// CPython random_getrandbits: first word carries the top `k % 32` bits.
    pub fn getrandbits(&mut self, k: u32) -> u32 {
        if k == 0 {
            return 0;
        }
        if k <= 32 {
            return self.genrand_u32() >> (32 - k);
        }
        self.genrand_u32()
    }

    /// CPython _randbelow_with_getrandbits.
    pub fn randbelow(&mut self, n: u32) -> u32 {
        if n <= 1 {
            return 0;
        }
        let k = 32 - n.leading_zeros();
        loop {
            let r = self.getrandbits(k);
            if r < n {
                return r;
            }
        }
    }
}

fn seed_words(seed: i64) -> Vec<u32> {
    let n = (seed as i128).unsigned_abs();
    if n == 0 {
        return vec![0];
    }
    let mut words = Vec::new();
    let mut v = n;
    while v != 0 {
        words.push((v & 0xffff_ffff) as u32);
        v >>= 32;
    }
    words
}
