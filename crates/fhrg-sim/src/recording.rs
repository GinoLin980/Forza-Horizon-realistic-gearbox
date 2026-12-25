//! Recordings of the app on disk, with what it takes to repeat what it did.

use fhrg_core::{CarProfile, Config, Controller};
use fhrg_telemetry::{RecordingReader, RecordingWriter};
use flate2::Compression;
use flate2::read::MultiGzDecoder;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Read};
use std::path::Path;

/// Compressed also because GitHub accepts no other binary files in an issue.
pub const EXTENSION: &str = "fhrec.gz";

/// The state of the shift logic at the start of a recording. Anybody may read
/// it in a bug report, so nothing about the player or their PC belongs here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notes {
    /// Version of the app.
    pub version: String,
    pub shifting: Config,
    pub cars: Vec<CarProfile>,
}

impl Notes {
    /// A controller that decides as the one in the app did.
    pub fn controller(&self) -> Controller {
        let mut controller = Controller::new(self.shifting);
        controller.import_profiles(self.cars.iter().cloned());
        controller
    }
}

pub struct Recorder(RecordingWriter<GzEncoder<BufWriter<File>>>);

impl Recorder {
    pub fn create(path: &Path, notes: &Notes) -> io::Result<Self> {
        let out = GzEncoder::new(BufWriter::new(File::create(path)?), Compression::fast());
        RecordingWriter::new(out, &serde_json::to_string(notes)?).map(Self)
    }

    pub fn push(&mut self, at_ms: u32, datagram: &[u8]) -> io::Result<()> {
        self.0.push(at_ms, datagram)
    }

    pub fn finish(self) -> io::Result<()> {
        self.0.finish()?.finish()?.into_inner().map_err(io::IntoInnerError::into_error)?;
        Ok(())
    }
}

/// Opens a recording, compressed or not.
pub fn open(path: &Path) -> io::Result<(Notes, RecordingReader<Box<dyn Read>>)> {
    let mut file = BufReader::new(File::open(path)?);
    let is_compressed = file.fill_buf()?.starts_with(&[0x1f, 0x8b]);
    let input: Box<dyn Read> = if is_compressed {
        Box::new(BufReader::new(MultiGzDecoder::new(file)))
    } else {
        Box::new(file)
    };
    let reader = RecordingReader::new(input)?;
    let notes = match reader.notes() {
        "" => Notes::default(),
        text => serde_json::from_str(text)?,
    };
    Ok((notes, reader))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comes_back_from_the_disk() {
        let path = std::env::temp_dir().join(format!("fhrg-{}.{EXTENSION}", std::process::id()));
        let cars = vec![CarProfile { ratios: vec![Some(1.5)], ..CarProfile::default() }];
        let notes = Notes { version: "1.2.3".into(), cars, ..Notes::default() };
        let mut recorder = Recorder::create(&path, &notes).unwrap();
        recorder.push(7, b"abc").unwrap();
        recorder.finish().unwrap();

        let (read, packets) = open(&path).unwrap();
        assert_eq!(read, notes);
        assert_eq!(packets.map(Result::unwrap).collect::<Vec<_>>(), [(7, b"abc".to_vec())]);
        std::fs::remove_file(&path).unwrap();
    }
}
