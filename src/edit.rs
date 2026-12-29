//! Edits made by hand on the timeline, kept apart from drawing so they can be tested.

use crate::model::*;

/// Shortest clip a drag can leave, seconds.
const SHORTEST: f64 = 0.1;

/// The topmost main-track clip at the playhead, including during a transition.
pub fn clip_at_frame(p: &Project, frame: i64) -> Option<u32> {
    p.layout().into_iter().rev()
        .find(|span| frame >= span.start && frame < span.start + span.len)
        .map(|span| p.clips[span.index].id)
}

/// Where a clip dropped at a timeline position goes: before the first clip whose middle is to the right.
pub fn insert_index(p: &Project, at: f64, moving: Option<u32>) -> usize {
    let mut index = 0;
    for l in p.layout() {
        if moving == Some(p.clips[l.index].id) {
            continue;
        }
        if at < p.seconds(l.start) + p.seconds(l.len) / 2.0 {
            break;
        }
        index += 1;
    }
    index
}

/// Moves a clip so that it becomes number `index` among the others.
pub fn reorder(p: &mut Project, id: u32, index: usize) {
    if let Some(from) = p.clips.iter().position(|c| c.id == id) {
        let c = p.clips.remove(from);
        p.clips.insert(index.min(p.clips.len()), c);
    }
}

/// Moves a clip's in point by `by` timeline seconds. `original` is the clip when the drag began.
pub fn trim_start(c: &mut Clip, original: &Clip, by: f64) {
    c.start = (original.start + by * c.speed).clamp(0.0, (original.end - SHORTEST * c.speed).max(0.0));
}

pub fn trim_end(c: &mut Clip, original: &Clip, by: f64, file: f64) {
    let shortest = original.start + SHORTEST * c.speed;
    c.end = (original.end + by * c.speed).clamp(shortest.min(file), file.max(shortest.min(file)));
}

/// A stretch on a free track: titles, overlays and music.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub id: u32,
    pub start: f64,
    pub end: f64,
}

/// Gives each span the first lane that is free, so nothing is hidden behind something else.
pub fn lanes(spans: &[Span]) -> (Vec<usize>, usize) {
    let mut order: Vec<usize> = (0..spans.len()).collect();
    order.sort_by(|a, b| spans[*a].start.total_cmp(&spans[*b].start));
    let (mut ends, mut out) = (Vec::<f64>::new(), vec![0; spans.len()]);
    for i in order {
        let lane = ends.iter().position(|e| *e <= spans[i].start + 1e-6).unwrap_or_else(|| {
            ends.push(0.0);
            ends.len() - 1
        });
        ends[lane] = spans[i].end;
        out[i] = lane;
    }
    (out, ends.len().max(1))
}

pub fn remove(p: &mut Project, id: u32) {
    p.clips.retain(|c| c.id != id);
    p.overlays.retain(|o| o.clip.id != id);
    p.titles.retain(|t| t.id != id);
    p.music.retain(|m| m.id != id);
}

/// Gives a clip what was just changed on another one, and nothing else. Which part of the file each plays is its own.
/// `join` is false for a clip that has none before it to change over from.
pub fn carry(before: &Clip, now: &Clip, to: &mut Clip, join: bool) {
    macro_rules! same { ($($($f:ident).+),*) => { $(if before.$($f).+ != now.$($f).+ { to.$($f).+ = now.$($f).+.clone(); })* } }
    same!(speed, volume_db, mute, fit, focus_x, focus_y, zoom, zoom_end, lut, denoise, sharpen, look, look_strength, fade_in, fade_out);
    same!(color.exposure, color.contrast, color.saturation, color.temperature, color.tint, color.highlights, color.shadows);
    same!(curves.all, curves.red, curves.green, curves.blue);
    if join {
        same!(transition);
    }
}

/// Copies one item from another version of the same project, wherever it lives. False if it is gone.
pub fn replace_item(p: &mut Project, from: &Project, id: u32) -> bool {
    macro_rules! copy { ($list:ident, $x:ident => $id:expr) => {
        if let (Some(a), Some(b)) = (p.$list.iter_mut().find(|$x| $id == id), from.$list.iter().find(|$x| $id == id)) {
            *a = b.clone();
            return true;
        }
    } }
    copy!(clips, c => c.id);
    copy!(overlays, o => o.clip.id);
    copy!(titles, t => t.id);
    copy!(music, m => m.id);
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> Project {
        let mut p = Project::new("t", 1920, 1080, (30, 1));
        p.clips = (1..=3).map(|id| Clip::new(id, "a.mp4".into(), 2.0)).collect();
        p
    }

    fn order(p: &Project) -> Vec<u32> {
        p.clips.iter().map(|c| c.id).collect()
    }

    #[test]
    fn dropping_a_clip_puts_it_where_the_marker_was() {
        let mut p = project();
        assert_eq!([0.5, 1.5, 3.5, 9.0].map(|t| insert_index(&p, t, None)), [0, 1, 2, 3]);
        let i = insert_index(&p, 5.9, Some(1));
        reorder(&mut p, 1, i);
        assert_eq!(order(&p), [2, 3, 1]);
        let i = insert_index(&p, 0.2, Some(1));
        reorder(&mut p, 1, i);
        assert_eq!(order(&p), [1, 2, 3]);
    }

    #[test]
    fn playhead_finds_current_clip_and_prefers_incoming_during_transition() {
        let mut p = project();
        p.clips[1].transition = Some(Transition { kind: TransitionKind::Dissolve, duration: 0.5 });
        assert_eq!(clip_at_frame(&p, 0), Some(1));
        assert_eq!(clip_at_frame(&p, 45), Some(2));
        assert_eq!(clip_at_frame(&p, p.total_frames()), None);
    }

    #[test]
    fn trimming_stays_inside_the_file_and_follows_speed() {
        let o = Clip { start: 1.0, end: 3.0, speed: 2.0, ..Clip::new(1, "a".into(), 5.0) };
        let mut c = o.clone();
        trim_start(&mut c, &o, -5.0);
        assert_eq!(c.start, 0.0);
        trim_start(&mut c, &o, 50.0);
        assert!((c.start - 2.8).abs() < 1e-9);
        let mut c = o.clone();
        trim_end(&mut c, &o, 0.5, 5.0);
        assert_eq!(c.end, 4.0);
        trim_end(&mut c, &o, 50.0, 5.0);
        assert_eq!(c.end, 5.0);
        trim_end(&mut c, &o, -50.0, 5.0);
        assert!((c.end - 1.2).abs() < 1e-9);
    }

    #[test]
    fn a_change_to_one_clip_reaches_the_others_without_their_own_settings() {
        let before = Clip::new(1, "a".into(), 5.0);
        let mut now = before.clone();
        now.color.exposure = 0.5;
        now.look = ColorLook::Cinematic2;
        now.transition = Some(Transition { kind: TransitionKind::Wipe, duration: 0.5 });
        let mut to = Clip { start: 2.0, speed: 0.5, color: Color { contrast: 1.3, ..Color::default() }, ..Clip::new(2, "b".into(), 9.0) };
        let expected = Clip { look: ColorLook::Cinematic2, color: Color { exposure: 0.5, ..to.color }, ..to.clone() };
        carry(&before, &now, &mut to, false);
        assert_eq!(to, expected);
    }

    #[test]
    fn overlapping_titles_get_their_own_lane() {
        let s = |id, start, end| Span { id, start, end };
        assert_eq!(lanes(&[s(1, 0.0, 3.0), s(2, 2.0, 4.0), s(3, 3.0, 5.0)]), (vec![0, 1, 0], 2));
        assert_eq!(lanes(&[]), (vec![], 1));
    }
}
