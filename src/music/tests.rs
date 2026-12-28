use super::*;

#[test]
fn keeps_real_subtitles_and_strips_video_labels() {
    assert_eq!(
        guess(
            "The Beatles - Demo: Part One (Video Game Version) - Official Video",
            None,
            None,
            None
        ),
        (
            "The Beatles".into(),
            "Demo: Part One (Video Game Version)".into()
        )
    );
    assert_eq!(
        guess("Demo - America [4K]", None, None, None),
        ("America".into(), "Demo".into())
    );
    assert_eq!(
        guess("A Song for America", None, None, None).0,
        "Unknown Artist"
    );
}

#[test]
fn accepts_only_single_youtube_videos() {
    let source = Source::youtube("https://youtu.be/Example0001?list=unused").unwrap();
    assert!(
        matches!(source, Source::YouTube(url) if url == "https://www.youtube.com/watch?v=Example0001")
    );
    for invalid in [
        "https://www.youtube.com/playlist?list=example",
        "https://www.youtube.com.example/watch?v=Example0001",
        "https://***@elsewhere.test/watch?v=Example0001",
        "http://youtu.be/Example0001",
        "https://youtu.be/Example0001/extra",
    ] {
        assert!(Source::youtube(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn exports_tagged_mp3_with_square_cover_without_overwriting() {
    smoke::conversion();
}
