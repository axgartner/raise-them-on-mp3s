use super::*;
use std::fs;

pub fn bundled() {
    assert!(super::bundled_dir().is_some(), "not a packaged build");
    for tool in ["ffmpeg", "ffprobe", "yt-dlp", "deno"] {
        run(tool, |cmd| {
            cmd.arg(if tool.starts_with("ff") {
                "-version"
            } else {
                "--version"
            });
        })
        .unwrap();
    }
    conversion();
}

pub fn conversion() {
    let scratch = tempfile::tempdir().unwrap();
    let input = scratch.path().join("source clip.wav");
    run("ffmpeg", |cmd| {
        cmd.args(["-v", "error", "-f", "lavfi", "-i", "anullsrc", "-t", "0.25"])
            .arg(&input);
    })
    .expect("could not generate silent test input");

    let cover = scratch.path().join("cover.ppm");
    let mut image = b"P6\n320 200\n255\n".to_vec();
    image.resize(image.len() + 320 * 200 * 3, 100);
    fs::write(&cover, image).unwrap();

    let tags = Tags {
        artist: "Example / Artist".into(),
        title: "Prueba: 1?".into(),
        album: "Test Clips".into(),
        source: "https://www.youtube.com/watch?v=Example0001".into(),
    };
    let source = Source::File(input);
    assert_eq!(source.inspect().unwrap().title, "source clip");
    assert!(
        source
            .save(
                &tags,
                Some(&scratch.path().join("missing.png")),
                scratch.path()
            )
            .is_err()
    );
    assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 2);
    let output = source.save(&tags, Some(&cover), scratch.path()).unwrap();
    assert_eq!(output.file_name().unwrap(), "Example Artist - Prueba 1.mp3");
    assert_eq!(
        Source::File(output.clone()).inspect().unwrap().title,
        tags.title
    );
    let probe = run("ffprobe", |cmd| {
        cmd.args([
            "-v",
            "error",
            "-show_format",
            "-show_streams",
            "-of",
            "json",
        ])
        .arg(&output);
    })
    .unwrap();
    let info: Value = serde_json::from_slice(&probe).unwrap();
    let meta = &info["format"]["tags"];
    assert_eq!(meta["artist"], tags.artist);
    assert_eq!(meta["album_artist"], tags.artist);
    assert_eq!(meta["title"], tags.title);
    assert_eq!(meta["album"], tags.album);
    assert_eq!(meta["Source"], tags.source);
    assert_eq!(info["streams"][0]["codec_name"], "mp3");
    assert_eq!(info["streams"][1]["codec_name"], "mjpeg");
    assert_eq!(info["streams"][1]["disposition"]["attached_pic"], 1);
    assert_eq!(info["streams"][1]["width"], 800);
    assert_eq!(info["streams"][1]["height"], 800);
    let before = fs::read(&output).unwrap();
    assert_eq!(&before[..4], b"ID3\x03");
    assert!(
        source
            .save(&tags, None, scratch.path())
            .unwrap_err()
            .contains("already exists")
    );
    assert_eq!(fs::read(output).unwrap(), before);
}
