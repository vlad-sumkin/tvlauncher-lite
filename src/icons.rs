//! Icons for Settings and Search, drawn from distance functions: white on transparent, tinted when drawn.
//! No picture files and no icon font: the TV's fonts have no symbols.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Search,
    Server,
    Tabs,
    Lock,
    Power,
    Info,
}

pub const ALL: [Icon; 6] = [
    Icon::Search,
    Icon::Server,
    Icon::Tabs,
    Icon::Lock,
    Icon::Power,
    Icon::Info,
];

/// The size the icons are made at, in pixels; they are drawn at this size or a little smaller.
pub const SIZE: i32 = 64;

type P = (f32, f32);

fn len(p: P) -> f32 {
    p.0.hypot(p.1)
}
fn sub(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1)
}
fn dot(a: P, b: P) -> f32 {
    a.0 * b.0 + a.1 * b.1
}
fn circle(p: P, c: P, r: f32) -> f32 {
    len(sub(p, c)) - r
}
fn ring(p: P, c: P, r: f32, t: f32) -> f32 {
    circle(p, c, r).abs() - t
}
fn rbox(p: P, c: P, h: P, r: f32) -> f32 {
    let q = ((p.0 - c.0).abs() - h.0 + r, (p.1 - c.1).abs() - h.1 + r);
    len((q.0.max(0.0), q.1.max(0.0))) + q.0.max(q.1).min(0.0) - r
}
fn seg(p: P, a: P, b: P, t: f32) -> f32 {
    let (pa, ba) = (sub(p, a), sub(b, a));
    let h = (dot(pa, ba) / dot(ba, ba)).clamp(0.0, 1.0);
    len(sub(pa, (ba.0 * h, ba.1 * h))) - t
}

fn shape(icon: Icon, p: P) -> f32 {
    const T: f32 = 0.085;
    let (x, y) = p;
    match icon {
        Icon::Info => ring(p, (0.0, 0.0), 0.8, T).min(circle(p, (0.0, -0.38), 0.11)).min(seg(
            p,
            (0.0, -0.08),
            (0.0, 0.44),
            T * 1.1,
        )),
        Icon::Search => ring(p, (-0.2, -0.2), 0.51, T).min(seg(p, (0.17, 0.17), (0.74, 0.74), T)),
        Icon::Tabs => {
            let back = rbox(p, (0.0, 0.16), (0.84, 0.56), 0.16).abs() - T;
            back.min(rbox(p, (-0.42, -0.5), (0.42, 0.16), 0.1))
        }
        Icon::Server => {
            let unit =
                |cy: f32| (rbox(p, (0.0, cy), (0.82, 0.3), 0.14).abs() - T * 0.9).min(circle(p, (-0.46, cy), 0.09));
            unit(-0.4).min(unit(0.4))
        }
        Icon::Lock => {
            let shackle = ring(p, (0.0, -0.3), 0.36, T)
                .max(y + 0.3)
                .min(seg(p, (-0.36, -0.3), (-0.36, 0.0), T))
                .min(seg(p, (0.36, -0.3), (0.36, 0.0), T));
            let body = rbox(p, (0.0, 0.3), (0.62, 0.46), 0.14).max(-circle(p, (0.0, 0.26), 0.12));
            shackle.min(body)
        }
        Icon::Power => {
            let arc = ring(p, (0.0, 0.08), 0.66, T).max(-(x.abs() - 0.3).max(y + 0.1));
            arc.min(seg(p, (0.0, -0.82), (0.0, -0.06), T))
        }
    }
}

/// How much of the pixel at `(px, py)` of an icon `size` pixels wide the shape covers (0 to 1).
pub fn coverage(icon: Icon, px: f32, py: f32, size: f32) -> f32 {
    let unit = 2.0 / size;
    let p = (px * unit - 1.0, py * unit - 1.0);
    (0.5 - shape(icon, p) / unit).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_ink_and_space_around_it() {
        let n = SIZE as usize;
        for icon in ALL {
            let at = |x: usize, y: usize| coverage(icon, x as f32 + 0.5, y as f32 + 0.5, SIZE as f32);
            let ink: f32 = (0..n * n).map(|i| at(i % n, i / n)).sum();
            let share = ink / (n * n) as f32;
            assert!((0.08..0.75).contains(&share), "{icon:?} covers {share}");
            let edge: f32 = (0..n).map(|i| at(i, 0) + at(0, i) + at(i, n - 1) + at(n - 1, i)).sum();
            assert!(edge < 1.0, "{icon:?} touches the edge");
        }
        assert_eq!(coverage(Icon::Info, 32.0, 32.0 + 8.0, 64.0), 1.0, "the stem of the i");
    }
}
