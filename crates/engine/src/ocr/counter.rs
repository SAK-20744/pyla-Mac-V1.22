use super::{Word, boxes, model::Engine, words};
use crate::{
    frame::{Frame, Rect},
    settings::{Region, TROPHY_REGION},
};
use anyhow::Result;

fn gold([b, g, r]: [u8; 3]) -> bool {
    r >= 180 && g.saturating_sub(b) >= 85 && r.saturating_sub(g) > 12
}

fn overlaps_cup(text: &Frame) -> bool {
    let edge = text.w.min(text.h.div_ceil(4));
    let rows = (0..text.h).filter(|&y| {
        text.row(y)[..3 * edge]
            .as_chunks::<3>()
            .0
            .iter()
            .copied()
            .any(gold)
    });
    rows.take(text.h.div_ceil(3)).count() * 3 >= text.h
}

pub(crate) fn from_words(image: &Frame, words: &[Word], region: Region) -> Option<u64> {
    let (word, count) = words::trophy_candidate(words, region)?;
    let text = image.crop(word.bounds);
    if region == TROPHY_REGION {
        let [left, top, right, bottom] = word.bounds;
        if left < region[0]
            || top < region[1]
            || right > region[2]
            || bottom > region[3]
            || text.w * 2 > 3 * word.text.len() * text.h
            || overlaps_cup(&text)
        {
            return None;
        }
    }
    let white = (0..text.h)
        .flat_map(|y| text.row(y).as_chunks::<3>().0)
        .filter(|&&[b, g, r]| {
            let low = b.min(g).min(r);
            low >= 160 && b.max(g).max(r) - low <= 48
        })
        .count();
    if white * 20 < text.w * text.h {
        return None;
    }
    if region == TROPHY_REGION && (1..=11).contains(&count) {
        let [x, y] = word.point;
        let half = 0.032 / image.ratio();
        let badge = image.crop([x - half, y - 0.032, x + half, y + 0.032]);
        let mut pink = 0;
        for y in 0..badge.h {
            for &[b, g, r] in badge.row(y).as_chunks::<3>().0 {
                if r > 110 && b > 95 && r.saturating_sub(g) > 55 && b.saturating_sub(g) > 43 {
                    pink += 1;
                }
            }
        }
        if pink * 4 > badge.w * badge.h {
            return None;
        }
    }
    Some(count)
}

fn cup_left_of(image: &Frame, digit: Rect) -> bool {
    let left = digit.x.saturating_sub(digit.h * 2);
    let right = digit.x.saturating_sub(digit.h / 4);
    if right - left < digit.h {
        return false;
    }
    let mut pixels = 0;
    for y in digit.y..digit.y + digit.h {
        pixels += image.row(y)[3 * left..3 * right]
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|&&pixel| gold(pixel))
            .count();
    }
    let area = (right - left) * digit.h;
    pixels * 4 > area && pixels * 8 < area * 7
}

pub(super) fn recognize(engine: &mut Engine, digits: &Frame) -> Result<Option<u64>> {
    let result = engine.recognize_batch(std::slice::from_ref(digits))?;
    let (text, score) = &result[0];
    if *score >= 0.8
        && let Some(number) = words::trophy_number(text)
    {
        return Ok(Some(number));
    }
    if digits.w <= digits.h && matches!(text.as_str(), "0" | "o") {
        let pixels = (0..digits.h)
            .flat_map(|y| digits.row(y).repeat(3))
            .collect();
        let strip = Frame::bgr(3 * digits.w, digits.h, pixels)?;
        let repeated = engine.recognize_batch(&[strip])?;
        if repeated[0].0 == "000" && repeated[0].1 >= 0.65 {
            return Ok(Some(0));
        }
    }
    Ok(None)
}

pub(super) fn digits(patch: &Frame) -> Option<Frame> {
    let h = patch.h.min(160);
    let w = (patch.w * h / patch.h).clamp(1, 512);
    let image = patch.resize(w, h);
    let mut mask = Vec::with_capacity(w * h);
    for y in 0..h {
        mask.extend(image.row(y).as_chunks::<3>().0.iter().map(|pixel| {
            if pixel.iter().all(|&v| v >= 170) {
                1.
            } else {
                0.
            }
        }));
    }
    let mut glyphs = Vec::new();
    for component in boxes::components(&mask, w) {
        let Some(first) = component.first() else {
            continue;
        };
        let (mut x, mut y, mut right, mut bottom) = (first.x, first.y, first.x, first.y);
        for p in &component {
            x = x.min(p.x);
            y = y.min(p.y);
            right = right.max(p.x);
            bottom = bottom.max(p.y);
        }
        let height = (bottom - y) as usize;
        let width = (right - x) as usize;
        if height >= 5
            && height * 16 >= h
            && height * 6 <= h
            && width * 4 >= height
            && width <= height * 4
        {
            glyphs.push(Rect {
                x: x as usize,
                y: y as usize,
                w: width,
                h: height,
            });
        }
    }
    glyphs.sort_unstable_by_key(|r| r.x);
    let mut found: Option<Rect> = None;
    for (i, &first) in glyphs.iter().enumerate() {
        if found.is_some_and(|r| first.x < r.x + r.w && first.y.abs_diff(r.y) <= r.h / 3)
            || !cup_left_of(&image, first)
        {
            continue;
        }
        let mut line = first;
        let mut separator = 0;
        let mut suffix_digits = 0;
        for next in &glyphs[i + 1..] {
            let gap = next.x.saturating_sub(line.x + line.w);
            if gap > first.h {
                break;
            }
            if next.y.abs_diff(first.y) <= first.h / 4 && next.h.abs_diff(first.h) <= first.h / 3 {
                if gap > first.h / 2 {
                    if separator != 0 {
                        return None;
                    }
                    separator = gap;
                }
                if separator != 0 {
                    suffix_digits += 1;
                }
                line.w = line.w.max(next.x + next.w - line.x);
                let bottom = (line.y + line.h).max(next.y + next.h);
                line.y = line.y.min(next.y);
                line.h = bottom - line.y;
            }
        }
        if found.is_some()
            || line.w > line.h * 4 + separator
            || separator != 0 && suffix_digits != 3
        {
            return None;
        }
        found = Some(line);
    }
    let line = found?;
    let margin = (line.h / 5).max(1);
    Some(image.view(Rect {
        x: line.x.saturating_sub(margin),
        y: line.y.saturating_sub(margin),
        w: line.w + 2 * margin,
        h: line.h + 2 * margin,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(w: usize, h: usize, pixel: impl Fn(usize, usize) -> [u8; 3]) -> Frame {
        let mut bytes = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                bytes.extend(pixel(x, y));
            }
        }
        Frame::bgr(w, h, bytes).unwrap()
    }

    #[test]
    fn find_one_group_of_digits_with_a_gold_cup_on_the_left() {
        let patch = |cup, duplicate| {
            image(200, 120, |x, y| {
                if (30..44).contains(&y) || duplicate && (70..84).contains(&y) {
                    match x {
                        60..73 if cup => return [16, 158, 255],
                        80..88 | 92..100 | 104..112 | 152..160 => return [255; 3],
                        _ => {}
                    }
                }
                [0; 3]
            })
        };
        assert!(digits(&patch(false, false)).is_none());
        assert!(digits(&patch(true, true)).is_none());
        let crop = digits(&patch(true, false)).unwrap();
        assert!((32..40).contains(&crop.w));
        assert!((14..22).contains(&crop.h));
        assert_eq!(
            crop.row(crop.h / 2).iter().filter(|&&c| c == 255).count(),
            3 * 8 * 3
        );
    }

    #[test]
    fn a_thousands_separator_must_not_leave_just_the_first_digit() {
        let patch = image(200, 120, |x, y| {
            if (30..47).contains(&y) {
                match x {
                    53..73 => return [16, 158, 255],
                    80..89 | 103..117 | 119..133 | 135..149 => return [255; 3],
                    _ => {}
                }
            }
            [0; 3]
        });
        let strip = digits(&patch).unwrap();
        assert!(strip.w >= 69);
        assert_eq!(
            strip.row(strip.h / 2).iter().filter(|&&c| c == 255).count(),
            (9 + 3 * 14) * 3
        );
    }

    #[test]
    fn a_trophy_icon_in_the_text_box_cannot_supply_a_leading_one() {
        let frame = image(400, 200, |x, y| {
            if (35..45).contains(&y) {
                match x {
                    168..178 => return [16, 158, 255],
                    182..188 | 190..196 | 198..204 => return [255; 3],
                    _ => {}
                }
            }
            [0; 3]
        });
        let label = |text: &str, left: f64| Word {
            text: text.to_owned(),
            point: [0.48, 0.20],
            bounds: [left, 0.17, 0.515, 0.23],
        };
        assert_eq!(
            from_words(&frame, &[label("1300", 0.44)], TROPHY_REGION),
            None
        );
        assert_eq!(
            from_words(&frame, &[label("300", 0.45)], TROPHY_REGION),
            Some(300)
        );
    }

    #[test]
    fn ignore_a_dimmed_lobby_and_the_pink_power_badge() {
        let words = [Word {
            text: "11".into(),
            point: [0.50, 0.20],
            bounds: [0.49, 0.19, 0.51, 0.21],
        }];
        let render = |bg, fg| {
            image(400, 200, |x, y| {
                if (196..204).contains(&x) && (38..42).contains(&y) {
                    fg
                } else {
                    bg
                }
            })
        };
        let bright = render([0; 3], [255; 3]);
        let dimmed = render([0; 3], [85; 3]);
        let badge = render([205, 40, 245], [255; 3]);
        let colored = render([0; 3], [175, 205, 255]);
        assert_eq!(from_words(&bright, &words, TROPHY_REGION), Some(11));
        assert_eq!(from_words(&dimmed, &words, TROPHY_REGION), None);
        assert_eq!(from_words(&badge, &words, TROPHY_REGION), None);
        assert_eq!(from_words(&colored, &words, TROPHY_REGION), None);
        let label = [Word {
            text: "1".into(),
            point: [0.50, 0.20],
            bounds: [0.45, 0.19, 0.55, 0.21],
        }];
        assert_eq!(from_words(&bright, &label, TROPHY_REGION), None);
        let clipped = [Word {
            text: "34".into(),
            point: [0.50, 0.12],
            bounds: [0.48, 0.09, 0.52, 0.15],
        }];
        let white = image(400, 200, |_, _| [255; 3]);
        assert_eq!(from_words(&white, &clipped, TROPHY_REGION), None);
        assert_eq!(
            from_words(&badge, &words, [0.48, 0.18, 0.52, 0.22]),
            Some(11)
        );
    }
}
