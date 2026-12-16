use super::*;

#[test]
fn test_animation_lines_are_grouped_with_their_first_time_and_count() {
    let log = "000010.5| WARN| Missing animation clip Spell1 for Viego\n\
               000011.0| WARN| Missing animation clip Spell1 for Viego\n\
               000012.0| ALWAYS| Connected to server\n\
               no separator but a submesh line\n";
    let lines = animation_lines(log);
    assert_eq!(lines.len(), 2);
    assert_eq!(
        lines.get("WARN| Missing animation clip Spell1 for Viego"),
        Some(&("000010.5".to_owned(), 2))
    );
    assert!(lines.contains_key("no separator but a submesh line"));
}

#[test]
fn test_the_number_of_distinct_lines_is_capped_and_tracing_runs_with_logs_on() {
    let log: String = (0..MAX_DISTINCT + 20)
        .map(|n| format!("{n}| mesh line {n}\n"))
        .collect();
    assert_eq!(animation_lines(&log).len(), MAX_DISTINCT);

    trace(&log);
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_test_writer()
        .finish();
    tracing::subscriber::with_default(subscriber, || trace(&log));
}

#[test]
fn lines_that_name_a_player_or_the_match_never_enter_the_trace() {
    let log = "000006.372| ALWAYS| GameStartInfo GPP match Id = 00000000-0000-0000-0000-000000000000, mapskin = Map\n\
               000006.472| ALWAYS|  ROST| CONNECTION READY | TeamOrder 0) 'Player#TAG' **LOCAL** - Champion(Viego) SkinID(0) PUUID(00000000-0000-0000-0000-000000000000)\n\
               000007.000| ALWAYS| Skin loaded for 'Player#TAG'\n\
               000008.000| WARN| Missing animation clip Spell1 for Viego\n";
    let lines = animation_lines(log);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines.contains_key("WARN| Missing animation clip Spell1 for Viego"));
}
