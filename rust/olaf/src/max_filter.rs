//! Perceptual frequency max filter (`olaf_max_filter_perceptual_van_herk.c`).
//!
//! Below bin 82 the window follows a perceptual table. From bin 82 up it is a
//! fixed 103-bin window computed with the van Herk/Gil-Werman algorithm.

const MIN_IDX: [u8; 82] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 9, 9, 9, 9, 9, 9, 9, 9, 10, 10, 11, 12, 12, 12, 13, 14, 14, 14, 15,
    15, 16, 16, 17, 17, 18, 19, 19, 19, 21, 21, 22, 22, 23, 23, 25, 25, 25, 26, 26, 26, 27, 27,
    27, 29, 29, 29, 31, 31, 31, 33, 33, 33, 35, 35, 35, 35, 37, 37, 37, 37, 39, 39, 39, 39, 41,
    41, 41, 41, 43, 43, 43, 43, 43,
];
const MAX_IDX: [u8; 82] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 16, 18, 19, 22, 23, 26, 27, 29, 31, 33, 35, 37, 37, 39, 41, 43,
    43, 47, 51, 51, 53, 53, 55, 55, 59, 63, 63, 63, 67, 67, 71, 71, 75, 75, 79, 79, 79, 83, 83,
    83, 87, 87, 87, 95, 95, 95, 99, 99, 99, 103, 103, 103, 111, 111, 111, 111, 119, 119, 119,
    119, 127, 127, 127, 127, 135, 135, 135, 135, 143, 143, 143, 143, 143,
];

const WIDTH: usize = 103;

#[inline]
fn fmax(a: f32, b: f32) -> f32 {
    if a > b {
        a
    } else {
        b
    }
}

fn van_herk_gil_werman(array: &[f32], maxvalues: &mut [f32]) {
    let size = array.len();
    let mut r = [0f32; WIDTH];
    let mut s = [0f32; WIDTH];
    let mut j = 0;
    while j < size - WIDTH + 1 {
        let rpos = (j + WIDTH - 1).min(size - 1);
        r[0] = array[rpos];
        let mut i = rpos.wrapping_sub(1);
        while i.wrapping_add(1) > j {
            r[rpos - i] = fmax(r[rpos - i - 1], array[i]);
            i = i.wrapping_sub(1);
        }
        s[0] = array[rpos];
        let m1 = (j + 2 * WIDTH - 1).min(size);
        for i in rpos + 1..m1 {
            s[i - rpos] = fmax(s[i - rpos - 1], array[i]);
        }
        for i in 0..m1 - rpos {
            maxvalues[j + i] = fmax(s[i], r[(rpos - j + 1) - i - 1]);
        }
        j += WIDTH;
    }
}

/// Neighbourhood maxima for bins `9..count` of `array` (10 <= count <= 512).
/// Bins below 9 of `maxvalues` are left untouched.
pub fn max_filter(array: &[f32], count: usize, maxvalues: &mut [f32]) {
    assert!((10..=512).contains(&count));
    const TRANSITION: usize = 82;
    const RADIUS: usize = WIDTH / 2;
    let stop = count.min(TRANSITION);

    // Both table bounds are nondecreasing. Keep the earliest winner until it
    // leaves the window, then rescan the remaining candidates.
    let (mut best, mut end) = (0usize, 0usize);
    for f in 9..stop {
        let lo = MIN_IDX[f] as usize;
        let hi = count.min(MAX_IDX[f] as usize);
        if best < lo {
            best = lo;
            end = lo + 1;
        }
        while end < hi {
            if array[end] > array[best] {
                best = end;
            }
            end += 1;
        }
        maxvalues[f] = array[best];
    }
    if count <= TRANSITION {
        return;
    }

    // Output 82 is centred on inputs 31..133. Only pass complete windows.
    let start = TRANSITION - RADIUS;
    if count - start >= WIDTH {
        van_herk_gil_werman(&array[start..count], &mut maxvalues[TRANSITION..]);
    }

    // Every remaining centre shares the same right edge. Grow one suffix
    // maximum backwards, even when there was no complete window.
    let mut peak = array[count - 1];
    let mut left = count - 1;
    let mut f = count;
    while f > TRANSITION && f > count - RADIUS {
        f -= 1;
        while left > f - RADIUS {
            left -= 1;
            if array[left] > peak {
                peak = array[left];
            }
        }
        maxvalues[f] = peak;
    }
}
