//! Planung des Texture Streamings (ohne GPU und Dateien, testbar).
//!
//! Jede Textur startet klein ([`FLOOR_SIZE`]). Der Renderer meldet je Material, wie viele Texel pro UV-Einheit von
//! der Kamera aus gebraucht werden ([`render::texture_demand`]); daraus folgt die Mip-Stufe. Passt die Summe nicht
//! ins Budget, sinkt der Bedarf aller Texturen um denselben Faktor. Nachladen geht sofort, Verkleinern erst nach
//! [`DOWNGRADE_DELAY`] (wie im GE), außer der Platz wird gebraucht.

use render::assets::TexFormat;

/// Längste Kante der Version, die immer geladen bleibt.
pub const FLOOR_SIZE: u32 = 128;
/// Sekunden, bis nicht mehr gebrauchte Stufen verworfen werden.
pub const DOWNGRADE_DELAY: f64 = 5.0;
/// Gleichzeitig nachgeladene Texturen; klein, damit neue Kamerapositionen schnell Vorrang bekommen.
pub const MAX_LOADING: usize = 24;

/// Eine streambare Textur. Stufen zählen ab der Originalgröße der Datei (0 = voll).
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub width: u32,
    pub height: u32,
    pub mips: u32,
    pub format: TexFormat,
    /// Größte erlaubte Version (aus „Maximale Texturgröße“).
    pub top: u32,
    /// Kleinste Version.
    pub floor: u32,
    /// Auf der GPU.
    pub level: u32,
    /// Vom Plan gewünscht.
    pub target: u32,
    /// Gerade im Ladethread.
    pub loading: Option<u32>,
    /// Seit wann eine kleinere Version reicht.
    pub idle_since: Option<f64>,
    /// Texel pro UV-Einheit (`INFINITY` = immer so scharf wie möglich).
    pub need: f32,
    /// Speicher der Version ab Stufe i.
    sizes: [u64; 16],
}

/// (größte, kleinste) Stufe einer Datei für `max_size`.
pub fn level_range(width: u32, height: u32, mips: u32, compressed: bool, max_size: u32) -> (u32, u32) {
    // BC-Texturen müssen auf der GPU ein Vielfaches von 4 als Basisgröße haben.
    let valid = |l: u32| !compressed || ((width >> l).is_multiple_of(4) && (height >> l).is_multiple_of(4) && width >> l > 0 && height >> l > 0);
    let fit = |size: u32| (0..mips).find(|&l| width.max(height) >> l <= size).unwrap_or(mips.saturating_sub(1));
    let top = fit(max_size);
    let floor = (top..=fit(FLOOR_SIZE).max(top)).rev().find(|&l| valid(l)).unwrap_or(top);
    (top, floor)
}

impl Item {
    pub fn new(width: u32, height: u32, mips: u32, format: TexFormat, max_size: u32) -> Self {
        let (top, floor) = level_range(width, height, mips, format.is_compressed(), max_size);
        let mut sizes = [0; 16];
        for l in (0..mips.min(16)).rev() {
            let below = sizes.get(l as usize + 1).copied().unwrap_or(0);
            sizes[l as usize] = below + format.level_size((width >> l).max(1), (height >> l).max(1)) as u64;
        }
        Self { sizes, width, height, mips, format, top, floor, level: floor, target: floor, loading: None, idle_since: None, need: 0.0 }
    }

    /// Speicher der Version ab Stufe `level`.
    pub fn bytes(&self, level: u32) -> u64 {
        self.sizes.get(level as usize).copied().unwrap_or(0)
    }

    /// Stufe, die `need` noch abdeckt. Maß ist die mittlere Kante, passend zur mittleren UV-Dichte.
    pub fn level_for(&self, need: f32) -> u32 {
        let size = ((self.width as f32) * (self.height as f32)).sqrt();
        let l = if need <= 0.0 { f32::INFINITY } else { (size / need).log2().floor().max(0.0) };
        (l as u32).clamp(self.top, self.floor)
    }

    /// Speicher jetzt bzw. nach dem laufenden Nachladen.
    pub fn committed(&self) -> u64 {
        self.bytes(self.loading.map_or(self.level, |l| l.min(self.level)))
    }
}

/// Setzt die Zielstufen, sodass ihre Summe (plus `fixed` nicht streambare Bytes) ins Budget passt, soweit die
/// kleinsten Versionen das zulassen. Rückgabe: nötige Verringerung in Mip-Stufen (0 = alles wie gewünscht).
pub fn plan(items: &mut [Item], fixed: u64, budget: u64, now: f64) -> f32 {
    let level = |i: &Item, bias: f32| {
        // Unbegrenzter Bedarf beginnt bei der vollen Größe, damit auch er sich verringern lässt.
        let full = ((i.width as f32) * (i.height as f32)).sqrt() / (1u32 << i.top) as f32;
        i.level_for(i.need.min(full) * 2f32.powf(-bias))
    };
    let total = |bias: f32, items: &[Item]| fixed + items.iter().map(|i| i.bytes(level(i, bias))).sum::<u64>();
    let mut bias = 0.0;
    if total(0.0, items) > budget {
        let (mut lo, mut hi) = (0.0f32, 16.0f32);
        for _ in 0..12 {
            let mid = (lo + hi) * 0.5;
            if total(mid, items) > budget { lo = mid } else { hi = mid }
        }
        bias = hi;
        for i in items.iter_mut() {
            i.target = level(i, hi);
        }
        // Gleich große Texturen fallen gemeinsam um eine Stufe. Den Rest des Budgets bekommen die mit dem größten Bedarf.
        let mut left = budget.saturating_sub(total(hi, items));
        let mut order: Vec<usize> = (0..items.len()).filter(|&k| level(&items[k], lo) < items[k].target).collect();
        order.sort_by(|&a, &b| items[b].need.total_cmp(&items[a].need));
        for k in order {
            let (better, i) = (level(&items[k], lo), &mut items[k]);
            let extra = i.bytes(better) - i.bytes(i.target);
            if extra <= left {
                left -= extra;
                i.target = better;
            }
        }
    } else {
        for i in items.iter_mut() {
            i.target = level(i, 0.0);
        }
    }
    for i in items {
        if i.target <= i.level {
            i.idle_since = None;
        } else if i.idle_since.is_none() {
            i.idle_since = Some(now);
        }
    }
    bias
}

/// Nächste Schritte: (Nachladen: Index → Stufe, Verkleinern: Index → Stufe, Sekunden bis zum nächsten Verkleinern).
#[derive(Debug, Default, PartialEq)]
pub struct Steps {
    pub load: Vec<(usize, u32)>,
    pub shrink: Vec<(usize, u32)>,
    pub wait: Option<f64>,
}

/// Wählt Schritte, ohne das Budget zu überschreiten. Die unschärfsten Texturen kommen zuerst.
pub fn steps(items: &[Item], fixed: u64, budget: u64, now: f64) -> Steps {
    let mut out = Steps::default();
    let mut used = fixed + items.iter().map(|i| i.committed()).sum::<u64>();
    let mut idle: Vec<(usize, f64)> = Vec::new();
    for (k, i) in items.iter().enumerate() {
        if i.target > i.level && i.loading.is_none() {
            idle.push((k, i.idle_since.unwrap_or(now)));
        }
    }
    idle.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut idle = idle.into_iter().peekable();
    let shrink = |k: usize, used: &mut u64, out: &mut Steps| {
        *used -= items[k].bytes(items[k].level) - items[k].bytes(items[k].target);
        out.shrink.push((k, items[k].target));
    };
    // Abgelaufene Wartezeit; über Budget (z. B. gerade gesenkt) sofort.
    while let Some(&(k, _)) = idle.peek().filter(|&&(_, since)| now - since >= DOWNGRADE_DELAY || used > budget) {
        shrink(k, &mut used, &mut out);
        idle.next();
    }
    let free = MAX_LOADING.saturating_sub(items.iter().filter(|i| i.loading.is_some()).count());
    let mut wanted: Vec<usize> = (0..items.len()).filter(|&k| items[k].target < items[k].level && items[k].loading.is_none()).collect();
    wanted.sort_by(|&a, &b| {
        let gap = |k: usize| items[k].level - items[k].target;
        gap(b).cmp(&gap(a)).then(items[b].need.total_cmp(&items[a].need))
    });
    for k in wanted.into_iter().take(free) {
        let extra = items[k].bytes(items[k].target) - items[k].bytes(items[k].level);
        while used + extra > budget {
            let Some((j, _)) = idle.next() else { break };
            shrink(j, &mut used, &mut out);
        }
        if used + extra <= budget {
            used += extra;
            out.load.push((k, items[k].target));
        }
    }
    out.wait = idle.map(|(_, since)| (since + DOWNGRADE_DELAY - now).max(0.0)).reduce(f64::min);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(w: u32, h: u32, need: f32) -> Item {
        Item { need, ..Item::new(w, h, w.max(h).ilog2() + 1, TexFormat::Bc7, 4096) }
    }

    /// Führt Planung und Schritte aus, bis nichts mehr passiert; prüft dabei in jedem Schritt das Budget.
    fn settle(items: &mut [Item], budget: u64, mut now: f64) -> f64 {
        for _ in 0..200 {
            plan(items, 0, budget, now);
            let s = steps(items, 0, budget, now);
            for &(k, l) in &s.shrink { items[k].level = l; }
            for &(k, l) in &s.load { items[k].loading = Some(l); }
            assert!(items.iter().map(Item::committed).sum::<u64>() <= budget, "Budget überschritten");
            for i in items.iter_mut() {
                if let Some(l) = i.loading.take() { i.level = l; }
            }
            match s.wait {
                _ if !s.load.is_empty() || !s.shrink.is_empty() => {}
                Some(w) => now += w,
                None => return now,
            }
        }
        panic!("kommt nicht zur Ruhe");
    }

    #[test]
    fn levels_follow_the_need() {
        let i = item(4096, 4096, 0.0);
        assert_eq!((i.top, i.floor), (0, 5), "4096 → 128");
        assert_eq!(i.level_for(5000.0), 0);
        assert_eq!(i.level_for(1000.0), 2, "1024 deckt 1000 ab");
        assert_eq!(i.level_for(1025.0), 1);
        assert_eq!(i.level_for(0.0), 5, "nicht zu sehen → kleinste Version");
        // 1024 × 4096: mittlere Kante 2048
        assert_eq!(item(1024, 4096, 0.0).level_for(2000.0), 0);
        assert_eq!(item(1024, 4096, 0.0).level_for(1000.0), 1);
    }

    #[test]
    fn small_and_flat_textures_keep_valid_sizes() {
        assert_eq!(level_range(64, 64, 7, true, 4096), (0, 0), "schon klein");
        assert_eq!(level_range(4096, 16, 13, true, 4096), (0, 2), "BC: Kante bleibt Vielfaches von 4");
        assert_eq!(level_range(2048, 2048, 1, true, 4096), (0, 0), "ohne Mips nicht streambar");
        assert_eq!(level_range(4096, 4096, 13, true, 1024), (2, 5), "maximale Texturgröße begrenzt");
    }

    #[test]
    fn streaming_reduces_memory_even_below_the_budget() {
        let mut items = vec![item(4096, 4096, 300.0), item(2048, 2048, f32::INFINITY)];
        settle(&mut items, u64::MAX / 2, 0.0);
        assert_eq!(items[0].level, 3, "512 reicht, obwohl Platz wäre");
        assert_eq!(items[1].level, 0);
    }

    #[test]
    fn budget_is_never_exceeded() {
        let mut items: Vec<Item> = (0..60).map(|k| item(4096, 4096, 200.0 * (k + 1) as f32)).collect();
        let budget = 200 << 20;
        let now = settle(&mut items, budget, 0.0);
        assert!(items[59].level < items[0].level, "naher Bedarf bleibt schärfer");
        // Kamera woanders: die scharfen Texturen wechseln, wieder innerhalb des Budgets
        for (k, i) in items.iter_mut().enumerate() { i.need = 200.0 * (60 - k) as f32; }
        let now = settle(&mut items, budget, now);
        assert!(items[0].level < items[59].level);
        // Budget gesenkt
        settle(&mut items, 60 << 20, now);
    }

    #[test]
    fn equal_textures_share_the_budget_without_waste() {
        let mut items: Vec<Item> = (0..40).map(|_| item(2048, 2048, f32::INFINITY)).collect();
        let budget = items[0].bytes(0) * 30;
        settle(&mut items, budget, 0.0);
        let used: u64 = items.iter().map(Item::committed).sum();
        assert!(used > budget * 9 / 10, "{used} von {budget}");
    }

    #[test]
    fn unused_detail_is_dropped_after_the_delay() {
        let mut items = vec![item(4096, 4096, 4096.0)];
        settle(&mut items, 1 << 30, 0.0);
        items[0].need = 0.0;
        plan(&mut items, 0, 1 << 30, 10.0);
        let s = |items: &mut Vec<Item>, now| steps(items, 0, 1 << 30, now);
        assert_eq!(s(&mut items, 12.0), Steps { wait: Some(3.0), ..Default::default() });
        assert_eq!(s(&mut items, 15.0).shrink, [(0, 5)]);
        // vorher wieder gebraucht: bleibt
        items[0].need = 4096.0;
        plan(&mut items, 0, 1 << 30, 13.0);
        assert_eq!(s(&mut items, 20.0), Steps::default());
    }

    #[test]
    fn fixed_textures_count_towards_the_budget() {
        let mut items = [item(4096, 4096, 4096.0)];
        let full = items[0].bytes(0);
        assert_eq!(plan(&mut items, 0, full, 0.0), 0.0);
        assert!(plan(&mut items, 1, full, 0.0) > 0.0);
        assert!(items[0].target > 0);
    }
}
