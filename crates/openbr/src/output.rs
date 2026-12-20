//! Tables and short formats for people.

use openbr_api::{Candidate, DetectedFace, HeadPose};

/// Prints rows under headers in aligned columns.
pub fn table(headers: &[&str], rows: &[Vec<String>]) {
    print!("{}", render(headers, rows));
}

pub fn render(headers: &[&str], rows: &[Vec<String>]) -> String {
    let mut widths: Vec<usize> = headers.iter().map(|h| h.chars().count()).collect();
    for r in rows {
        for (i, c) in r.iter().enumerate() {
            if i < widths.len() {
                widths[i] = widths[i].max(c.chars().count());
            }
        }
    }
    let line = |cells: Vec<&str>| {
        let mut s = String::new();
        for (i, c) in cells.iter().enumerate() {
            if i + 1 == cells.len() {
                s.push_str(c);
            } else {
                s.push_str(&format!("{c:<w$}  ", w = widths[i]));
            }
        }
        s.trim_end().to_string() + "\n"
    };
    let mut out = line(headers.to_vec());
    for r in rows {
        out.push_str(&line(r.iter().map(String::as_str).collect()));
    }
    out
}

pub fn bbox(f: &DetectedFace) -> String {
    format!(
        "{:.0},{:.0} {:.0}x{:.0}",
        f.bbox.x, f.bbox.y, f.bbox.width, f.bbox.height
    )
}

fn deg(v: f32) -> String {
    let r = v.round();
    if r == 0.0 {
        "0".into()
    } else {
        format!("{r:+.0}")
    }
}

pub fn pose(p: Option<HeadPose>) -> String {
    match p {
        Some(p) => format!("{}/{}/{}", deg(p.yaw), deg(p.pitch), deg(p.roll)),
        None => "-".into(),
    }
}

pub fn candidate(c: Option<&Candidate>) -> (String, String, String) {
    match c {
        Some(c) => (
            c.name.clone(),
            format!("{:.3}", c.score),
            format!("{:.2}", c.confidence),
        ),
        None => ("-".into(), "-".into(), "-".into()),
    }
}

pub fn ms(t: u64) -> String {
    format!("{:02}:{:02}.{}", t / 60_000, t / 1000 % 60, t / 100 % 10)
}

pub fn or_dash(s: Option<&str>) -> String {
    s.filter(|s| !s.is_empty()).unwrap_or("-").to_string()
}

pub fn json(v: &impl serde::Serialize) {
    println!(
        "{}",
        serde_json::to_string_pretty(v).unwrap_or_else(|_| "null".into())
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_align() {
        let out = render(
            &["A", "BB"],
            &[
                vec!["xxx".into(), "1".into()],
                vec!["y".into(), "22".into()],
            ],
        );
        assert_eq!(out, "A    BB\nxxx  1\ny    22\n");
    }

    #[test]
    fn poses() {
        let p = HeadPose {
            yaw: -0.2,
            pitch: 12.6,
            roll: -3.0,
        };
        assert_eq!(pose(Some(p)), "0/+13/-3");
        assert_eq!(pose(None), "-");
    }

    #[test]
    fn times() {
        assert_eq!(ms(65_432), "01:05.4");
        assert_eq!(ms(0), "00:00.0");
    }
}
