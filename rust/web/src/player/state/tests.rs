use super::*;

fn t(name: &str) -> Track {
    Rc::new(
        json!({"id": name, "title": name, "duration_ms": 200_000, "release_id": "r", "album": "A"}),
    )
}
fn ts(names: &str) -> Vec<Track> {
    names.split_whitespace().map(t).collect()
}
/// "a b+ c~": user entries carry +, similar ones ~.
fn shown(s: &State) -> String {
    let sign = |t: &Track| match origin(t) {
        "user" => "+",
        "autoplay" => "~",
        _ => "",
    };
    s.queue
        .iter()
        .map(|t| format!("{}{}", id(t), sign(t)))
        .collect::<Vec<_>>()
        .join(" ")
}
fn playing(names: &str, index: usize) -> State {
    let mut s = State::default();
    s.start(&ts(names), index, None);
    s.status = Status::Playing;
    s.cmd = Cmd::None;
    s
}

#[test]
fn starts_and_moves_through_the_queue() {
    let mut s = playing("a b c", 1);
    assert_eq!((id(s.current().unwrap()), s.duration), ("b", 200.));
    s.next(true);
    assert_eq!(
        (s.index, s.cmd, s.status),
        (2, Cmd::Load, Status::Buffering)
    );
    s.next(true);
    assert_eq!((s.index, s.cmd, s.status), (2, Cmd::Pause, Status::Paused));
    s.repeat = Repeat::Queue;
    s.next(false);
    assert_eq!((s.index, s.cmd), (0, Cmd::Load));
    s.previous();
    assert_eq!(s.index, 2);
    s.time = 4.;
    s.previous();
    assert_eq!((s.index, s.cmd, s.time), (2, Cmd::Restart, 0.));
    s.repeat = Repeat::Track;
    s.next(false);
    assert_eq!((s.index, s.cmd), (2, Cmd::Restart));
}

#[test]
fn nothing_but_the_user_starts_playback() {
    let mut s = State::default();
    s.enqueue(&ts("a b"));
    assert_eq!(
        (s.status, s.cmd, s.queue.len()),
        (Status::Paused, Cmd::Pause, 2)
    );
    let mut s = State::default();
    s.play_next(&ts("a"));
    assert_eq!(s.status, Status::Paused);
    let saved =
        json!({"queue": [{"id": "a", "title": "a"}], "status": "playing", "currentTime": 7});
    let mut s = State::restore(&saved, vec![], vec![]);
    assert_eq!((s.status, s.cmd, s.time), (Status::Paused, Cmd::None, 7.));
    s.enqueue(&ts("b"));
    s.remove(0);
    assert_eq!(
        (s.status, s.cmd, shown(&s)),
        (Status::Paused, Cmd::Pause, "b+".into())
    );
    s.undo_clear(&playing("x", 0));
    assert_eq!(shown(&s), "b+");
}

#[test]
fn queued_tracks_come_before_the_rest_of_the_list() {
    let mut s = playing("a b c", 0);
    s.enqueue(&ts("x"));
    s.enqueue(&ts("y"));
    s.play_next(&ts("m n"));
    assert_eq!(shown(&s), "a m+ n+ x+ y+ b c");
    s.play_next(&ts("c a"));
    assert_eq!(shown(&s), "a c+ m+ n+ x+ y+ b");
    s.go(3);
    s.play_next(&ts("c"));
    assert_eq!((shown(&s), s.index), ("a m+ n+ c+ x+ y+ b".into(), 2));
}

#[test]
fn a_moved_entry_joins_the_section_it_lands_in() {
    let mut s = playing("a b c d", 1);
    s.append_autoplay(&ts("s"), &[]);
    s.reorder(3, 2);
    assert_eq!(shown(&s), "a b d+ c s~");
    s.reorder(2, 4);
    assert_eq!(shown(&s), "a b c s~ d~");
    s.reorder(0, 3);
    assert_eq!((shown(&s), s.index), ("b c s~ a~ d~".into(), 0));
    s.reorder(0, 2);
    assert_eq!((shown(&s), s.index), ("c s~ b a~ d~".into(), 2));
    s.reorder(9, 0);
    assert_eq!(s.queue.len(), 5);
}

#[test]
fn removes_and_clears() {
    let mut s = playing("a b c", 1);
    s.remove(0);
    assert_eq!((s.index, s.cmd), (0, Cmd::None));
    s.remove(0);
    assert_eq!(
        (shown(&s), s.cmd, s.active()),
        ("c".into(), Cmd::Load, true)
    );
    s.remove(0);
    assert_eq!((s.status, s.cmd), (Status::Idle, Cmd::Pause));
    let mut s = playing("a b c", 1);
    s.clear_upcoming();
    assert_eq!(shown(&s), "a b");
    let before = s.clone();
    s.clear();
    s.undo_clear(&before);
    assert_eq!(
        (shown(&s), s.index, s.active(), s.cmd),
        ("a b".into(), 1, true, Cmd::Play)
    );
}

#[test]
fn shuffle_touches_the_list_only_and_can_be_undone() {
    let mut s = playing("a b c d", 1);
    s.enqueue(&ts("x"));
    s.append_autoplay(&ts("s"), &[]);
    s.time = 9.;
    s.set_shuffle(true, || 0.);
    assert_eq!(
        (shown(&s), s.index, s.time),
        ("b x+ c d a s~".into(), 0, 9.)
    );
    s.set_shuffle(false, || 0.);
    assert_eq!((shown(&s), s.index), ("a b x+ c d s~".into(), 1));
    // A queued track that plays goes on behind the list track before it.
    s.set_shuffle(true, || 0.5);
    s.go(1);
    s.remove(3);
    s.clear_upcoming();
    s.set_shuffle(false, || 0.);
    assert_eq!((shown(&s), s.index), ("b x+".into(), 1));
    // The same track twice stays twice.
    let mut s = playing("a a b", 1);
    s.set_shuffle(true, || 0.);
    s.set_shuffle(false, || 0.);
    assert_eq!(shown(&s), "a a b");
}

#[test]
fn similar_tracks_follow_only_a_queue_that_ends() {
    let mut s = playing("a b c d", 0);
    assert!(!s.wants_autoplay());
    s.go(1);
    assert!(s.wants_autoplay());
    s.enqueue(&ts("x"));
    s.append_autoplay(&ts("a x s p s q"), &["p".into()]);
    assert_eq!(shown(&s), "a b x+ c d s~ q~");
    assert_eq!(id(s.autoplay_seed().unwrap()), "d");
    let many: String = (0..30).map(|n| format!("n{n} ")).collect();
    s.append_autoplay(&ts(&many), &[]);
    assert_eq!(s.queue.len(), 7 + AUTOPLAY_BATCH);
    s.index = s.queue.len() - 1;
    s.sleep("15", 0.);
    assert!(!s.wants_autoplay());
    s.sleep("off", 0.);
    s.pause();
    assert!(!s.wants_autoplay());
}

#[test]
fn a_radio_from_the_playing_track_carries_on() {
    let mut s = playing("a b", 1);
    s.time = 50.;
    let seed = s.current().cloned();
    s.radio(seed.as_ref(), &ts("b x y"), "b");
    assert_eq!(
        (shown(&s), s.index, s.time, s.cmd),
        ("b x y".into(), 0, 50., Cmd::None)
    );
    assert_eq!(s.context.as_ref().unwrap()["title"], "Radio: b");
    s.radio(Some(&t("z")), &ts("x"), "z");
    assert_eq!((shown(&s), s.cmd), ("z x".into(), Cmd::Load));
}

#[test]
fn sleep_timer_ends_playback() {
    let mut s = playing("a b", 0);
    s.sleep("end_of_track", 0.);
    assert_eq!(s.upcoming(), None);
    s.repeat = Repeat::Track;
    s.next(false);
    assert_eq!((s.index, s.status, &*s.sleep), (0, Status::Paused, "off"));
    let mut s = playing("a", 0);
    let other = Rc::new(json!({"id": "b", "title": "b", "release_id": "q", "album": "B"}));
    s.enqueue(&[other]);
    s.sleep("end_of_album", 0.);
    assert_eq!(s.upcoming(), None);
    s.sleep("15", 1000.);
    assert!(!s.check_sleep(900_999.) && s.active());
    assert!(s.check_sleep(901_000.) && s.status == Status::Paused && s.sleep == "off");
}

#[test]
fn takes_over_a_handoff() {
    let mut s = playing("a", 0);
    s.sound.volume = 0.3;
    s.sleep("15", 0.);
    s.resume(&ts("x y"), 1, 500., Repeat::Queue);
    assert_eq!(
        (s.index, s.time, s.repeat, s.cmd),
        (1, 199.75, Repeat::Queue, Cmd::Load)
    );
    assert_eq!((s.sound.volume, &*s.sleep), (0.3, "off"));
    s.resume(&ts("x"), 1, 0., Repeat::Off);
    s.resume(&ts("x"), 0, f64::NAN, Repeat::Off);
    assert_eq!(s.queue.len(), 2);
}

#[test]
fn saved_sessions_survive_a_round_trip_and_broken_values() {
    let mut s = playing("a b c", 1);
    s.enqueue(&ts("x"));
    s.set_shuffle(true, || 0.);
    s.repeat = Repeat::Queue;
    s.time = 12.5;
    s.tune(|s| s.preamp = -3.);
    let saved = serde_json::to_value(&s).unwrap();
    assert_eq!(
        (
            &saved["queueIndex"],
            &saved["repeatMode"],
            &saved["schemaVersion"]
        ),
        (&json!(0), &json!("queue"), &json!(2))
    );
    let mut back = State::restore(&saved, vec![], vec![]);
    assert_eq!(
        (shown(&back), back.time, back.repeat, back.sound.preamp),
        (shown(&s), 12.5, Repeat::Queue, -3.)
    );
    back.set_shuffle(false, || 0.);
    assert_eq!(shown(&back), "a b x+ c");
    let odd = json!({
        "queue": [{"id": " "}, {"id": "a", "title": "a", "queueOrigin": "odd"}, null, {"id": "b"}],
        "queueIndex": -1, "volume": 9, "crossfadeSeconds": "x", "graphicBands": [1, 2], "balance": 0.5,
        "parametricFilters": [{"id": "f", "enabled": true, "type": "odd", "frequency": 1, "gain": 99, "q": 0}],
        "queueContext": {"kind": "album"}, "repeatMode": 4,
    });
    let s = State::restore(&odd, vec![], vec![]);
    assert_eq!(
        (shown(&s), s.index, s.context.is_none(), s.repeat),
        ("a".into(), 0, true, Repeat::Off)
    );
    assert_eq!(
        (s.sound.volume, s.sound.crossfade_seconds, s.sound.balance),
        (1., 0., 0.5)
    );
    let f = &s.sound.parametric_filters[0];
    assert_eq!(
        (&*f.kind, f.frequency, f.gain, f.q),
        ("peaking", 20., 18., 0.1)
    );
    assert!(
        State::restore(&Value::Null, vec![], vec![])
            .current()
            .is_none()
    );
}

#[test]
fn keeps_each_track_once_in_the_history() {
    let mut s = playing("a b", 0);
    s.go(1);
    s.go(0);
    let ids: Vec<&str> = s.history.iter().map(|h| id(&h["track"])).collect();
    assert_eq!(ids, ["a", "b"]);
    let many: String = (0..120).map(|n| format!("n{n} ")).collect();
    s.start(&ts(&many), 0, None);
    (0..120).for_each(|n| s.go(n));
    assert_eq!(s.history.len(), HISTORY);
}

#[test]
fn boosts_lower_the_preamp() {
    let mut s = State::default();
    s.preset("bass_boost");
    assert_eq!(s.sound.headroom(), -5.5);
    s.tune(|s| s.eq_mode = "parametric".into());
    assert_eq!(s.sound.headroom(), 0.);
    s.tune(|s| s.parametric_filters[0].gain = 4.);
    assert_eq!(s.sound.headroom(), -4.);
    s.tune(|s| s.auto_headroom = false);
    assert_eq!(s.sound.headroom(), 0.);
    s.save_preset(" Mein ", 5.);
    s.preset("flat");
    s.preset("custom-5");
    assert_eq!(
        (s.sound.graphic_bands[0], &*s.presets[0].name),
        (5.5, "Mein")
    );
}

#[test]
fn consecutive_album_tracks_play_without_a_fade() {
    let track = |disc, n| json!({"release_id": "r", "disc_number": disc, "track_number": n});
    assert!(consecutive(&track(1, 1), &track(1, 2)));
    assert!(consecutive(&track(1, 9), &track(2, 1)));
    assert!(!consecutive(&track(1, 1), &track(1, 3)));
    assert!(!consecutive(&json!({}), &json!({"track_number": 1})));
}

#[test]
fn counts_plays_and_skips_by_time_heard() {
    let mut heard = Tracker::default();
    let plays = (0..40)
        .filter(|n| heard.tick("a", true, f64::from(*n) * 1000., 200., 1.))
        .count();
    assert_eq!(plays, 1);
    assert!(!heard.skip("a", true, 40_000.));
    let mut heard = Tracker::default();
    heard.tick("a", true, 0., 200., 1.);
    // A jump of the clock counts as one second at most.
    assert!(!heard.tick("a", true, 90_000., 200., 1.));
    assert!(!heard.skip("a", true, 90_000.));
    heard.tick("a", true, 91_000., 200., 1.);
    assert!(!heard.skip("b", true, 91_000.));
    assert!(!heard.skip("a", false, 300_000.));
    assert!(heard.skip("a", false, 100_000.));
    assert!(!heard.skip("a", true, 100_000.));
}

#[test]
fn reads_timed_lyrics() {
    let lines =
        parse_lrc("[ar:Ü]\n[00:12.50]Zwei\r\n[00:01.5][01:02]Öfter \n[00:xx]nein\nfrei\n[00:20]");
    let want = [(1.5, "Öfter"), (12.5, "Zwei"), (20., ""), (62., "Öfter")];
    assert_eq!(lines, want.map(|(at, words)| (at, words.to_owned())));
}

#[test]
fn keys_belong_to_the_player_only_as_agreed() {
    assert_eq!(shortcut(" ", false, false), Some(Key::Toggle));
    assert_eq!(shortcut(" ", false, true), None);
    assert_eq!(shortcut("ArrowUp", false, false), None);
    assert_eq!(shortcut("ArrowUp", true, false), Some(Key::Louder));
    assert_eq!(shortcut("ArrowLeft", true, false), Some(Key::Previous));
    assert_eq!(shortcut("M", true, false), None);
    assert_eq!(shortcut("?", true, false), Some(Key::Help));
}

#[test]
fn late_library_page_preserves_order_and_ignores_replaced_queue() {
    let mut s = State::default();
    s.place(&ts("a b c"), 0, None);
    let token = Rc::downgrade(&s.queue);
    s.extend_list(&token, &ts("d e"));
    assert_eq!(shown(&s), "a b c d e");
    assert_eq!(s.index, 0);
    assert!(!s.active());
    let token = Rc::downgrade(&s.queue);
    s.place(&ts("a b c d e"), 0, None);
    s.extend_list(&token, &ts("f"));
    assert_eq!(shown(&s), "a b c d e");
}

#[test]
fn volume_reaches_200_percent_and_is_saved() {
    let mut s = playing("a", 0);
    assert_eq!(s.sound.volume, 1.);
    s.tune(|s| s.volume = 3.);
    assert_eq!(s.sound.volume, MAX_VOLUME);
    s.tune(|s| s.volume = 1.5);
    let saved = serde_json::to_value(&s).unwrap();
    let back = State::restore(&saved, vec![], vec![]);
    assert_eq!((back.sound.volume, back.boost), (1.5, true));
    // Steps of a key press meet 100 % exactly, which needs no amplifier.
    s.tune(|s| s.volume = 0.3);
    for _ in 0..14 {
        s.tune(|s| s.volume += 0.05);
    }
    assert_eq!(s.sound.volume, 1.);
}
