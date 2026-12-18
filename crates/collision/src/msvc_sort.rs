//! Port of the MSVC STL `std::sort` (introsort, `_ISORT_MAX = 32`).
//!
//! GE welds `tm` vertices with a tolerance comparator that is not a strict weak ordering; the result then
//! depends on the exact sequence of comparisons and swaps. This port reproduces it element for element
//! (verified against all 701 `tm` attachments of mapUS).

const ISORT_MAX: usize = 32;

pub fn sort<T: Copy>(a: &mut [T], lt: &impl Fn(&T, &T) -> bool) {
    let n = a.len();
    sort_rec(a, 0, n, n as isize, lt);
}

fn sort_rec<T: Copy>(a: &mut [T], mut first: usize, mut last: usize, mut ideal: isize, lt: &impl Fn(&T, &T) -> bool) {
    loop {
        if last - first <= ISORT_MAX {
            insertion(a, first, last, lt);
            return;
        }
        if ideal <= 0 {
            make_heap(a, first, last, lt);
            sort_heap(a, first, last, lt);
            return;
        }
        let (m0, m1) = partition(a, first, last, lt);
        ideal = (ideal >> 1) + (ideal >> 2);
        if m0 - first < last - m1 {
            sort_rec(a, first, m0, ideal, lt);
            first = m1;
        } else {
            sort_rec(a, m1, last, ideal, lt);
            last = m0;
        }
    }
}

fn insertion<T: Copy>(a: &mut [T], first: usize, last: usize, lt: &impl Fn(&T, &T) -> bool) {
    if first == last {
        return;
    }
    let mut mid = first + 1;
    while mid != last {
        let val = a[mid];
        if lt(&val, &a[first]) {
            a.copy_within(first..mid, first + 1);
            a[first] = val;
        } else {
            let mut hole = mid;
            while lt(&val, &a[hole - 1]) {
                a[hole] = a[hole - 1];
                hole -= 1;
            }
            a[hole] = val;
        }
        mid += 1;
    }
}

fn med3<T: Copy>(a: &mut [T], f: usize, m: usize, l: usize, lt: &impl Fn(&T, &T) -> bool) {
    if lt(&a[m], &a[f]) {
        a.swap(m, f);
    }
    if lt(&a[l], &a[m]) {
        a.swap(l, m);
        if lt(&a[m], &a[f]) {
            a.swap(m, f);
        }
    }
}

fn guess_median<T: Copy>(a: &mut [T], f: usize, m: usize, l: usize, lt: &impl Fn(&T, &T) -> bool) {
    let count = l - f;
    if 40 < count {
        let step = (count + 1) >> 3;
        let two = step << 1;
        med3(a, f, f + step, f + two, lt);
        med3(a, m - step, m, m + step, lt);
        med3(a, l - two, l - step, l, lt);
        med3(a, f + step, m, l - step, lt);
    } else {
        med3(a, f, m, l, lt);
    }
}

fn partition<T: Copy>(a: &mut [T], first: usize, last: usize, lt: &impl Fn(&T, &T) -> bool) -> (usize, usize) {
    let mid = first + ((last - first) >> 1);
    guess_median(a, first, mid, last - 1, lt);
    let mut pf = mid;
    let mut pl = pf + 1;
    while first < pf && !lt(&a[pf - 1], &a[pf]) && !lt(&a[pf], &a[pf - 1]) {
        pf -= 1;
    }
    while pl < last && !lt(&a[pl], &a[pf]) && !lt(&a[pf], &a[pl]) {
        pl += 1;
    }
    let mut gf = pl;
    let mut gl = pf;
    loop {
        while gf < last {
            if lt(&a[pf], &a[gf]) {
            } else if lt(&a[gf], &a[pf]) {
                break;
            } else if pl != gf {
                a.swap(pl, gf);
                pl += 1;
            } else {
                pl += 1;
            }
            gf += 1;
        }
        while first < gl {
            if lt(&a[gl - 1], &a[pf]) {
            } else if lt(&a[pf], &a[gl - 1]) {
                break;
            } else {
                pf -= 1;
                if pf != gl - 1 {
                    a.swap(pf, gl - 1);
                }
            }
            gl -= 1;
        }
        if gl == first && gf == last {
            return (pf, pl);
        }
        if gl == first {
            if pl != gf {
                a.swap(pf, pl);
            }
            pl += 1;
            a.swap(pf, gf);
            pf += 1;
            gf += 1;
        } else if gf == last {
            gl -= 1;
            pf -= 1;
            if gl != pf {
                a.swap(gl, pf);
            }
            pl -= 1;
            a.swap(pf, pl);
        } else {
            gl -= 1;
            a.swap(gf, gl);
            gf += 1;
        }
    }
}

// Heap fallback (only after ~1.5·log2(n) bad partitions). MSVC `_Push_heap_by_index` / `_Pop_heap_hole_by_index`.
fn push_heap_by_index<T: Copy>(a: &mut [T], base: usize, mut hole: usize, top: usize, val: T, lt: &impl Fn(&T, &T) -> bool) {
    let mut idx = if hole > 0 { (hole - 1) >> 1 } else { 0 };
    while top < hole && lt(&a[base + idx], &val) {
        a[base + hole] = a[base + idx];
        hole = idx;
        if hole == 0 {
            break;
        }
        idx = (hole - 1) >> 1;
    }
    a[base + hole] = val;
}

fn pop_heap_hole_by_index<T: Copy>(a: &mut [T], base: usize, mut hole: usize, bottom: usize, val: T, lt: &impl Fn(&T, &T) -> bool) {
    let top = hole;
    let mut idx = hole;
    let max_non_leaf = if bottom > 0 { (bottom - 1) >> 1 } else { 0 };
    while idx < max_non_leaf {
        idx = 2 * idx + 2;
        if lt(&a[base + idx], &a[base + idx - 1]) {
            idx -= 1;
        }
        a[base + hole] = a[base + idx];
        hole = idx;
    }
    if idx == max_non_leaf && bottom.is_multiple_of(2) {
        a[base + hole] = a[base + bottom - 1];
        hole = bottom - 1;
    }
    push_heap_by_index(a, base, hole, top, val, lt);
}

fn make_heap<T: Copy>(a: &mut [T], first: usize, last: usize, lt: &impl Fn(&T, &T) -> bool) {
    let bottom = last - first;
    let mut hole = bottom >> 1;
    while hole > 0 {
        hole -= 1;
        let val = a[first + hole];
        pop_heap_hole_by_index(a, first, hole, bottom, val, lt);
    }
}

fn sort_heap<T: Copy>(a: &mut [T], first: usize, mut last: usize, lt: &impl Fn(&T, &T) -> bool) {
    while last - first >= 2 {
        last -= 1;
        let val = a[last];
        a[last] = a[first];
        pop_heap_hole_by_index(a, first, 0, last - first, val, lt);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn sorts_like_a_sort() {
        let mut s = 12345u64;
        for n in [0usize, 1, 5, 33, 41, 100, 1000, 5000] {
            let mut v: Vec<u32> = (0..n)
                .map(|_| {
                    s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    (s >> 40) as u32 % 97
                })
                .collect();
            let mut w = v.clone();
            w.sort();
            super::sort(&mut v, &|a, b| a < b);
            assert_eq!(v, w);
            let mut h = v.clone();
            h.reverse();
            super::make_heap(&mut h, 0, n, &|a: &u32, b: &u32| a < b);
            super::sort_heap(&mut h, 0, n, &|a: &u32, b: &u32| a < b);
            assert_eq!(h, w);
        }
    }
}
