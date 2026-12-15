//! The sound for new messages and incoming files: a short two-note chime,
//! made here. The Windows notification sounds are too faint or short to
//! notice on some speakers, and are missing in the "No sounds" scheme.
//! Linux has no sound call without a C library, so it is played by the
//! sound system's own player (PipeWire's, PulseAudio's or ALSA's); macOS's
//! is `afplay`.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(windows)]
use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_NODEFAULT, SND_SYNC};

const RATE: u32 = 44_100;

/// Plays on a thread of its own: a sound started from a short-lived thread
/// (a connection handler) is cut off when that thread ends.
pub fn chime() {
    std::thread::spawn(|| {
        static WARNED: AtomicBool = AtomicBool::new(false);
        if !play() && !WARNED.swap(true, Ordering::Relaxed) {
            log::warn!("couldn't play the notification sound (no audio device?)");
        }
    });
}

/// Waits for the end. `false` when Windows couldn't play it (no audio device).
#[cfg(windows)]
pub fn play() -> bool {
    static WAV: OnceLock<Vec<u8>> = OnceLock::new();
    let wav = WAV.get_or_init(wav);
    // SAFETY: `wav` is a complete WAV file that lives for the whole program.
    unsafe {
        PlaySoundW(
            wav.as_ptr().cast(),
            0,
            SND_MEMORY | SND_NODEFAULT | SND_SYNC,
        ) != 0
    }
}

/// Waits for the end. `false` when macOS's own player couldn't play it.
#[cfg(target_os = "macos")]
pub fn play() -> bool {
    use std::process::{Command, Stdio};
    static FILE: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();
    let Some(file) = FILE.get_or_init(|| {
        let path = std::env::temp_dir().join("wireferry-chime.wav");
        std::fs::write(&path, wav()).ok().map(|_| path)
    }) else {
        return false;
    };
    Command::new("afplay")
        .arg(file)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Waits for the end. `false` when no player could play it.
#[cfg(target_os = "linux")]
pub fn play() -> bool {
    use std::process::{Command, Stdio};
    static FILE: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();
    let Some(file) = FILE.get_or_init(|| {
        let dir = std::env::var_os("XDG_RUNTIME_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let path = dir.join("wireferry-chime.wav");
        std::fs::write(&path, wav()).ok().map(|_| path)
    }) else {
        return false;
    };
    ["pw-play", "paplay", "aplay"].into_iter().any(|player| {
        let mut cmd = Command::new(player);
        if player == "aplay" {
            cmd.arg("-q");
        }
        cmd.arg(file)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

fn samples() -> Vec<i16> {
    // (frequency, start, length) in Hz and seconds; the second rings longer.
    let notes = [(659.25f32, 0.0f32, 0.30f32), (880.0, 0.16, 0.60)];
    let total = notes
        .iter()
        .map(|&(_, at, len)| at + len)
        .fold(0.0, f32::max);
    let mut mix = vec![0.0f32; (total * RATE as f32) as usize];
    for (freq, at, len) in notes {
        let start = (at * RATE as f32) as usize;
        let n = (len * RATE as f32) as usize;
        for i in 0..n {
            let t = i as f32 / RATE as f32;
            // A 5 ms rise (no click), then an exponential fade to silence.
            let envelope =
                (t / 0.005).min(1.0) * (-5.0 * t / len).exp() * (1.0 - i as f32 / n as f32);
            let phase = 2.0 * std::f32::consts::PI * freq * t;
            mix[start + i] += envelope * (phase.sin() + 0.25 * (2.0 * phase).sin());
        }
    }
    // Loud enough to notice, without clipping where the notes overlap.
    let peak = mix
        .iter()
        .fold(0.0f32, |m, v| m.max(v.abs()))
        .max(f32::EPSILON);
    mix.iter()
        .map(|v| (v / peak * 0.8 * i16::MAX as f32) as i16)
        .collect()
}

fn wav() -> Vec<u8> {
    let samples = samples();
    let data_len = (samples.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // fmt chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes()); // bytes per second
    wav.extend_from_slice(&2u16.to_le_bytes()); // bytes per sample
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        wav.extend_from_slice(&s.to_le_bytes());
    }
    wav
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Makes a noise, so only on request:
    /// `cargo test --lib sound::tests::plays -- --ignored`
    #[test]
    #[ignore]
    fn plays() {
        std::thread::sleep(std::time::Duration::from_secs(3));
        assert!(play(), "Windows couldn't play the sound");
    }

    #[test]
    fn the_chime_is_a_valid_wav_of_under_a_second() {
        let wav = wav();
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(&wav[8..16], b"WAVEfmt ");
        let riff = u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize;
        let data = u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize;
        assert_eq!((riff + 8, data + 44), (wav.len(), wav.len()));
        let seconds = data as f32 / (RATE * 2) as f32;
        assert!((0.5..1.0).contains(&seconds), "{seconds} s");
    }

    #[test]
    fn the_chime_is_loud_but_never_clips() {
        let s = samples();
        let peak = s.iter().map(|v| v.unsigned_abs()).max().unwrap();
        assert!(peak > i16::MAX as u16 / 2 && peak < i16::MAX as u16);
        // No clicks.
        assert!(s[0].unsigned_abs() < 500 && s[s.len() - 1].unsigned_abs() < 500);
    }
}
