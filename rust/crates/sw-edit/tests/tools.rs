//! Every tool, pixel by pixel, on small pictures drawn as text: `#` is ink, `r` is red, `.` is empty.

use sw_edit::{Doc, Mirror, Op, Rgba};

const INK: Rgba = [20, 40, 200, 255];
const RED: Rgba = [200, 30, 30, 255];
const CLEAR: Rgba = [0, 0, 0, 0];

fn show(doc: &Doc) -> String {
    let w = doc.width() as usize;
    let mark = |p: &Rgba| match *p {
        INK => '#',
        RED => 'r',
        CLEAR => '.',
        _ => '?',
    };
    doc.pixels().chunks(w).map(|row| row.iter().map(mark).collect::<String>()).collect::<Vec<_>>().join("\n")
}

fn drawn(width: u32, height: u32, ops: &[Op]) -> String {
    let mut doc = Doc::new(width, height).unwrap();
    for op in ops {
        doc.apply(op, "You").unwrap();
    }
    show(&doc)
}

fn stroke(points: &[[i32; 2]], pixel_perfect: bool) -> Op {
    Op::Stroke { points: points.to_vec(), colour: INK, size: 1, pixel_perfect, mirror: Mirror::None }
}

fn dot_at(x: i32) -> Op {
    stroke(&[[x, 0]], false)
}

#[test]
fn a_stroke_joins_its_samples_and_a_single_tap_is_one_pixel() {
    assert_eq!(drawn(5, 3, &[stroke(&[[0, 0], [4, 2]], false)]), "#....\n.##..\n...##");
    assert_eq!(drawn(3, 3, &[stroke(&[[1, 1]], false)]), "...\n.#.\n...");
    assert_eq!(drawn(4, 2, &[stroke(&[[0, 0], [3, 0], [3, 1]], false)]), "####\n...#");
}

#[test]
fn pixel_perfect_drops_the_corner_of_an_l_step() {
    let steps = [[0, 0], [1, 0], [1, 1], [2, 1], [2, 2], [3, 2], [3, 3]];
    assert_eq!(drawn(4, 4, &[stroke(&steps, false)]), "##..\n.##.\n..##\n...#");
    assert_eq!(drawn(4, 4, &[stroke(&steps, true)]), "#...\n.#..\n..#.\n...#");
    // a long run that turns once is a real right angle: only its corner pixel goes
    assert_eq!(drawn(3, 3, &[stroke(&[[0, 0], [2, 0], [2, 2]], true)]), "##.\n..#\n..#");
    // pixel-perfect is a 1 px rule: a wider brush is left alone
    let wide = |pixel_perfect| Op::Stroke { points: steps.to_vec(), colour: INK, size: 2, pixel_perfect, mirror: Mirror::None };
    assert_eq!(drawn(4, 4, &[wide(true)]), drawn(4, 4, &[wide(false)]));
}

#[test]
fn brush_sizes_and_drawing_off_the_edge() {
    let dot = |size| Op::Stroke { points: vec![[2, 2]], colour: INK, size, pixel_perfect: false, mirror: Mirror::None };
    assert_eq!(drawn(5, 5, &[dot(2)]), ".....\n.....\n..##.\n..##.\n.....");
    assert_eq!(drawn(5, 5, &[dot(3)]), ".....\n.###.\n.###.\n.###.\n.....");
    assert_eq!(drawn(3, 2, &[stroke(&[[-5, 0], [9, 0]], false)]), "###\n...");
    assert_eq!(drawn(3, 2, &[stroke(&[[-5, -5], [-2, -9]], false)]), "...\n...");
    let mut doc = Doc::new(3, 3).unwrap();
    for size in [0, 65] {
        let err = doc.apply(&dot(size), "You").unwrap_err();
        assert_eq!(err, format!("a brush is 1 to 64 px across, not {size}"));
    }
    assert!(doc.history().is_empty());
}

#[test]
fn eraser_is_a_stroke_of_nothing() {
    let all = Op::Rect { from: [0, 0], to: [2, 2], colour: INK, filled: true, mirror: Mirror::None };
    let rub = Op::Stroke { points: vec![[0, 1], [2, 1]], colour: CLEAR, size: 1, pixel_perfect: false, mirror: Mirror::None };
    assert_eq!(drawn(3, 3, &[all, rub]), "###\n...\n###");
}

#[test]
fn line_rectangle_and_ellipse() {
    let line = Op::Line { from: [0, 3], to: [3, 0], colour: INK, size: 1, mirror: Mirror::None };
    assert_eq!(drawn(4, 4, &[line]), "...#\n..#.\n.#..\n#...");
    let rect = |filled| Op::Rect { from: [3, 2], to: [0, 0], colour: INK, filled, mirror: Mirror::None };
    assert_eq!(drawn(5, 4, &[rect(false)]), "####.\n#..#.\n####.\n.....");
    assert_eq!(drawn(5, 4, &[rect(true)]), "####.\n####.\n####.\n.....");
    // a box that hangs off the picture keeps its real edges: no outline is invented at the border
    let off = Op::Rect { from: [-2, -2], to: [1, 1], colour: INK, filled: false, mirror: Mirror::None };
    assert_eq!(drawn(3, 3, &[off]), ".#.\n##.\n...");
    let oval = |filled| Op::Ellipse { from: [0, 0], to: [6, 4], colour: INK, filled, mirror: Mirror::None };
    assert_eq!(drawn(7, 5, &[oval(false)]), ".#####.\n#.....#\n#.....#\n#.....#\n.#####.");
    assert_eq!(drawn(7, 5, &[oval(true)]), ".#####.\n#######\n#######\n#######\n.#####.");
    let dot = Op::Ellipse { from: [1, 1], to: [1, 1], colour: INK, filled: false, mirror: Mirror::None };
    assert_eq!(drawn(3, 3, &[dot]), "...\n.#.\n...");
}

#[test]
fn mirror_draws_the_twin_pixels() {
    let dot = |mirror| Op::Stroke { points: vec![[0, 0]], colour: INK, size: 1, pixel_perfect: false, mirror };
    assert_eq!(drawn(4, 3, &[dot(Mirror::X)]), "#..#\n....\n....");
    assert_eq!(drawn(4, 3, &[dot(Mirror::Y)]), "#...\n....\n#...");
    assert_eq!(drawn(4, 3, &[dot(Mirror::Both)]), "#..#\n....\n#..#");
    // on the middle column of an odd width the twin is the pixel itself: one change, not two
    let mut doc = Doc::new(3, 1).unwrap();
    let middle = Op::Stroke { points: vec![[1, 0]], colour: INK, size: 1, pixel_perfect: false, mirror: Mirror::X };
    assert_eq!(doc.apply(&middle, "You"), Ok(1));
}

#[test]
fn fill_stops_at_other_colours_and_does_not_leak_through_corners() {
    let wall = Op::Line { from: [2, 0], to: [0, 2], colour: INK, size: 1, mirror: Mirror::None };
    let fill = |at, everywhere| Op::Fill { at, colour: RED, everywhere };
    assert_eq!(drawn(4, 4, &[wall.clone(), fill([0, 0], false)]), "rr#.\nr#..\n#...\n....");
    assert_eq!(drawn(4, 4, &[wall.clone(), fill([3, 3], false)]), "..#r\n.#rr\n#rrr\nrrrr");
    assert_eq!(drawn(4, 4, &[wall.clone(), fill([0, 0], true)]), "rr#r\nr#rr\n#rrr\nrrrr");
    assert_eq!(drawn(4, 4, &[wall.clone(), fill([2, 0], false)]), "..r.\n.#..\n#...\n....");
    // filling with the colour already there, or off the picture, does nothing and leaves no history
    let mut doc = Doc::new(2, 2).unwrap();
    assert_eq!(doc.apply(&Op::Fill { at: [0, 0], colour: CLEAR, everywhere: false }, "You"), Ok(0));
    assert_eq!(doc.apply(&fill([9, 9], false), "You"), Ok(0));
    assert!(doc.history().is_empty() && !doc.dirty());
}

#[test]
fn replace_colour_changes_every_pixel_of_it() {
    let ops = [
        Op::Line { from: [0, 0], to: [2, 0], colour: INK, size: 1, mirror: Mirror::None },
        Op::Line { from: [0, 2], to: [2, 2], colour: INK, size: 1, mirror: Mirror::None },
        Op::Replace { from: INK, to: RED },
    ];
    assert_eq!(drawn(3, 3, &ops), "rrr\n...\nrrr");
    assert_eq!(drawn(3, 3, &[ops[0].clone(), Op::Replace { from: INK, to: CLEAR }]), "...\n...\n...");
}

#[test]
fn undo_and_redo_walk_one_shared_history() {
    let mut doc = Doc::new(4, 1).unwrap();
    assert_eq!(doc.apply(&dot_at(0), "You"), Ok(1));
    assert_eq!(doc.apply(&dot_at(1), "Agent"), Ok(1));
    assert_eq!(doc.apply(&dot_at(1), "You"), Ok(0), "drawing the same colour again changes nothing");
    assert_eq!(doc.apply(&Op::Replace { from: INK, to: RED }, "Agent"), Ok(2));
    let lines = |doc: &Doc| doc.history().iter().map(|e| format!("{}{}: {}", if e.undone { "~" } else { "" }, e.who, e.label)).collect::<Vec<_>>();
    assert_eq!(lines(&doc), ["You: pencil #1428c8, 1 px", "Agent: pencil #1428c8, 1 px", "Agent: replace #1428c8 with #c81e1e, 2 px"]);
    assert_eq!(show(&doc), "rr..");

    assert_eq!(doc.undo().as_deref(), Some("replace #1428c8 with #c81e1e, 2 px"));
    assert_eq!(doc.undo().as_deref(), Some("pencil #1428c8, 1 px"));
    assert_eq!(show(&doc), "#...");
    assert_eq!(lines(&doc), ["You: pencil #1428c8, 1 px", "~Agent: pencil #1428c8, 1 px", "~Agent: replace #1428c8 with #c81e1e, 2 px"]);
    assert_eq!(doc.redo().as_deref(), Some("pencil #1428c8, 1 px"));
    assert_eq!(show(&doc), "##..");

    // a new change drops what could have been redone
    doc.apply(&dot_at(3), "You").unwrap();
    assert_eq!(doc.redo(), None);
    assert_eq!(show(&doc), "##.#");
    while doc.undo().is_some() {}
    assert_eq!(show(&doc), "....");
    assert_eq!(doc.undo(), None);
}

#[test]
fn dirty_follows_the_saved_point_through_undo_and_redo() {
    let mut doc = Doc::new(2, 1).unwrap();
    assert!(!doc.dirty());
    doc.apply(&dot_at(0), "You").unwrap();
    assert!(doc.dirty());
    doc.mark_saved();
    assert!(!doc.dirty());
    doc.undo();
    assert!(doc.dirty(), "the saved picture had the pixel");
    doc.redo();
    assert!(!doc.dirty());
    doc.undo();
    doc.apply(&dot_at(1), "You").unwrap(); // the saved state can no longer be reached
    doc.undo();
    assert!(doc.dirty());
    doc.redo();
    assert!(doc.dirty());
}

#[test]
fn preview_shows_the_result_and_changes_nothing() {
    let mut doc = Doc::new(3, 1).unwrap();
    let op = stroke(&[[0, 0], [2, 0]], false);
    let shown = doc.preview(&op).unwrap();
    assert_eq!(show(&doc), "...");
    assert!(doc.history().is_empty());
    doc.apply(&op, "You").unwrap();
    assert_eq!(shown, doc.rgba());
}

#[test]
fn png_round_trip_and_refusals() {
    let mut doc = Doc::new(5, 4).unwrap();
    doc.apply(&Op::Ellipse { from: [0, 0], to: [4, 3], colour: INK, filled: true, mirror: Mirror::None }, "You").unwrap();
    doc.apply(&Op::Stroke { points: vec![[2, 1]], colour: [9, 8, 7, 128], size: 1, pixel_perfect: false, mirror: Mirror::None }, "You").unwrap();
    let again = Doc::from_png(&doc.to_png().unwrap()).unwrap();
    assert_eq!((again.width(), again.height()), (5, 4));
    assert_eq!(again.pixels(), doc.pixels());
    assert!(again.history().is_empty() && !again.dirty());
    assert_eq!(doc.colours(8)[0], INK);
    assert_eq!(doc.colours(8).len(), 2);
    assert_eq!(doc.colours(1), [INK]);
    assert_eq!(doc.get(2, 1), Some([9, 8, 7, 128]));
    assert_eq!(doc.get(5, 0), None);

    assert!(Doc::from_png(b"not a picture").unwrap_err().starts_with("not a PNG picture"));
    assert_eq!(Doc::new(0, 4).unwrap_err(), "a picture must be 1 to 4096 px on each side, not 0 x 4");
    assert_eq!(Doc::new(4097, 4).unwrap_err(), "a picture must be 1 to 4096 px on each side, not 4097 x 4");
}

#[test]
fn an_operation_is_plain_data_an_agent_can_send() {
    let op: Op = serde_json::from_str(r#"{"tool": "stroke", "points": [[0, 0], [2, 0]], "colour": [20, 40, 200, 255]}"#).unwrap();
    assert_eq!(op, stroke(&[[0, 0], [2, 0]], false));
    let op: Op = serde_json::from_str(r#"{"tool": "rect", "from": [0, 0], "to": [1, 1], "colour": [0, 0, 0, 0], "filled": true, "mirror": "both"}"#).unwrap();
    assert_eq!(op, Op::Rect { from: [0, 0], to: [1, 1], colour: CLEAR, filled: true, mirror: Mirror::Both });
    assert!(serde_json::from_str::<Op>(r#"{"tool": "smudge"}"#).is_err());
    assert!(serde_json::from_str::<Op>(r#"{"tool": "fill", "at": [0, 0]}"#).is_err(), "a fill needs a colour");
}

#[test]
fn a_set_of_pixels_is_one_change_and_a_pixel_listed_twice_keeps_its_first_colour() {
    let mut doc = Doc::new(3, 2).unwrap();
    let op = Op::Pixels { cells: vec![([0, 0], INK), ([2, 1], RED), ([0, 0], RED), ([5, 5], RED), ([-1, 0], RED)] };
    assert_eq!(doc.apply(&op, "Agent").unwrap(), 2, "what lies off the picture is dropped");
    assert_eq!(show(&doc), "#..\n..r");
    assert_eq!(doc.history().last().unwrap().label, "pixels, 2 px");
    doc.undo();
    assert_eq!(show(&doc), "...\n...", "one Undo takes all of it back");
}

#[test]
fn the_picture_drawn_large_has_square_pixels_over_a_colour() {
    let mut doc = Doc::new(2, 1).unwrap();
    doc.apply(&Op::Pixels { cells: vec![([0, 0], RED), ([1, 0], [0, 0, 255, 128])] }, "You").unwrap();
    let png = doc.view_png(3, 1, [255, 0, 255, 255]).unwrap();
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().unwrap();
    let mut data = vec![0; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut data).unwrap();
    assert_eq!((reader.info().width, reader.info().height), (6, 3));
    let at = |x: usize, y: usize| data[(y * 6 + x) * 4..(y * 6 + x) * 4 + 4].to_vec();
    for y in 0..3 {
        assert_eq!((at(0, y), at(2, y)), (vec![200, 30, 30, 255], vec![200, 30, 30, 255]));
        assert_eq!(at(3, y), vec![127, 0, 255, 255], "half see-through blue over magenta");
    }
    let empty = Doc::new(1, 1).unwrap().view_png(1, 1, [255, 0, 255, 255]).unwrap();
    assert!(Doc::from_png(&empty).unwrap().pixels() == [[255, 0, 255, 255]], "a see-through pixel shows the colour under it");
}

#[test]
fn a_large_picture_is_shown_smaller_by_taking_every_nth_pixel() {
    let mut doc = Doc::new(5, 2).unwrap();
    doc.apply(&Op::Pixels { cells: vec![([0, 0], RED), ([2, 0], INK), ([4, 0], RED)] }, "You").unwrap();
    let small = Doc::from_png(&doc.view_png(1, 2, [255, 0, 255, 255]).unwrap()).unwrap();
    assert_eq!((small.width(), small.height()), (3, 1));
    assert_eq!(small.pixels(), [RED, INK, RED]);
}

#[test]
fn a_recolour_keeps_the_shading_and_can_stay_in_one_part() {
    let blue = |b: u8| [20, 60, b, 255];
    // two blue parts with shading, split by a see-through pixel of the very same blue; a far colour at the end
    let mut doc = Doc::new(6, 1).unwrap();
    let start = vec![([0, 0], blue(180)), ([1, 0], blue(150)), ([2, 0], [20, 60, 180, 0]), ([3, 0], blue(170)), ([4, 0], blue(200)), ([5, 0], [0, 255, 0, 255])];
    doc.apply(&Op::Pixels { cells: start.clone() }, "You").unwrap();
    let red = [200, 30, 30, 255];
    let op = |near, at| Op::Recolour { from: blue(180), to: red, near, at };

    // everywhere: each pixel moves by its own difference, so the darker one stays darker
    assert_eq!(doc.apply(&op(40, None), "Agent").unwrap(), 4);
    assert_eq!(&doc.pixels()[..5], &[red, [200, 30, 0, 255], [20, 60, 180, 0], [200, 30, 20, 255], [200, 30, 50, 255]], "a see-through pixel is left, whatever its colour");
    assert_eq!(doc.get(5, 0), Some([0, 255, 0, 255]), "a colour further than near is left");
    assert_eq!(doc.history().last().unwrap().label, "recolour #143cb4 to #c81e1e, near 40, 4 px");
    doc.undo();

    // near is a distance: 25 reaches 150 and 200 from 180 only in part
    assert_eq!(doc.apply(&op(25, None), "Agent").unwrap(), 3);
    doc.undo();

    // with at, only the part joined to that pixel
    assert_eq!(doc.apply(&op(40, Some([4, 0])), "Agent").unwrap(), 2);
    assert_eq!((doc.get(0, 0), doc.get(3, 0)), (Some(blue(180)), Some([200, 30, 20, 255])));
    assert_eq!(doc.history().last().unwrap().label, "recolour #143cb4 to #c81e1e, near 40, one part, 2 px");
    doc.undo();
    assert_eq!(doc.apply(&op(40, Some([2, 0])), "Agent").unwrap(), 0, "a see-through pixel starts nothing");
    assert_eq!(doc.apply(&op(40, Some([5, 0])), "Agent").unwrap(), 0, "nor a pixel that is not near");
    assert_eq!(doc.apply(&Op::Recolour { from: blue(180), to: [0, 0, 0, 0], near: 40, at: None }, "Agent").unwrap(), 4, "erase");
    assert_eq!(doc.get(4, 0), Some([0, 0, 0, 0]));
}

