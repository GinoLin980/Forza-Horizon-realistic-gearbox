//! Telemetry recordings: raw datagrams with their arrival time.
//!
//! Users can attach a recording to a bug report and it replays bit-for-bit in
//! the test bench. Format: the magic, `u32 len, len bytes` of notes, then
//! `u32 millis, u16 len, len bytes` per datagram, all little endian. Version 1
//! had no notes.

use std::io::{self, Read, Write};

const MAGIC: &[u8; 7] = b"FHREC\0\0";
const VERSION: u8 = 2;

pub struct RecordingWriter<W: Write> {
    out: W,
}

impl<W: Write> RecordingWriter<W> {
    /// `notes` say how the recording came about, in whatever form the reader
    /// expects.
    pub fn new(mut out: W, notes: &str) -> io::Result<Self> {
        let len = u32::try_from(notes.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "notes too long"))?;
        out.write_all(MAGIC)?;
        out.write_all(&[VERSION])?;
        out.write_all(&len.to_le_bytes())?;
        out.write_all(notes.as_bytes())?;
        Ok(Self { out })
    }

    /// `at_ms` is the arrival time relative to the start of the recording.
    pub fn push(&mut self, at_ms: u32, datagram: &[u8]) -> io::Result<()> {
        let len = u16::try_from(datagram.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "datagram too long"))?;
        self.out.write_all(&at_ms.to_le_bytes())?;
        self.out.write_all(&len.to_le_bytes())?;
        self.out.write_all(datagram)
    }

    pub fn finish(mut self) -> io::Result<W> {
        self.out.flush()?;
        Ok(self.out)
    }
}

pub struct RecordingReader<R: Read> {
    input: R,
    notes: String,
}

impl<R: Read> RecordingReader<R> {
    pub fn new(mut input: R) -> io::Result<Self> {
        let invalid = |what| io::Error::new(io::ErrorKind::InvalidData, what);
        let mut magic = [0; 8];
        input.read_exact(&mut magic)?;
        let mut notes = String::new();
        match magic.strip_prefix(MAGIC) {
            Some([1]) => {}
            Some(&[VERSION]) => {
                let mut len = [0; 4];
                input.read_exact(&mut len)?;
                let len = u32::from_le_bytes(len).into();
                // Not allocated in advance: the length may be nonsense.
                if input.by_ref().take(len).read_to_string(&mut notes)? as u64 != len {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
            }
            Some(_) => return Err(invalid("a recording of a newer version")),
            None => return Err(invalid("not an FHRG recording")),
        }
        Ok(Self { input, notes })
    }

    /// Empty for recordings of version 1.
    pub fn notes(&self) -> &str {
        &self.notes
    }
}

impl<R: Read> Iterator for RecordingReader<R> {
    type Item = io::Result<(u32, Vec<u8>)>;

    fn next(&mut self) -> Option<Self::Item> {
        let mut head = [0; 6];
        match self.input.read(&mut head[..1]) {
            Ok(0) => return None,
            Ok(_) => {}
            Err(e) => return Some(Err(e)),
        }
        let mut rest = || {
            self.input.read_exact(&mut head[1..])?;
            let at = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
            let mut data = vec![0; usize::from(u16::from_le_bytes([head[4], head[5]]))];
            self.input.read_exact(&mut data)?;
            Ok((at, data))
        };
        Some(rest())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut w = RecordingWriter::new(Vec::new(), "a red car").unwrap();
        w.push(0, b"abc").unwrap();
        w.push(16, b"").unwrap();
        let bytes = w.finish().unwrap();
        let reader = RecordingReader::new(&bytes[..]).unwrap();
        assert_eq!(reader.notes(), "a red car");
        let got: Vec<_> = reader.map(Result::unwrap).collect();
        assert_eq!(got, [(0, b"abc".to_vec()), (16, vec![])]);
    }

    #[test]
    fn reads_the_first_version() {
        let bytes = b"FHREC\0\0\x01\x05\0\0\0\x02\0hi";
        let reader = RecordingReader::new(&bytes[..]).unwrap();
        assert_eq!(reader.notes(), "");
        assert_eq!(reader.map(Result::unwrap).collect::<Vec<_>>(), [(5, b"hi".to_vec())]);
    }

    #[test]
    fn truncated_recording_reports_an_error() {
        let mut w = RecordingWriter::new(Vec::new(), "").unwrap();
        w.push(0, b"abc").unwrap();
        let bytes = w.finish().unwrap();
        let mut r = RecordingReader::new(&bytes[..bytes.len() - 1]).unwrap();
        assert!(r.next().unwrap().is_err());
        for bad in [&b"nonsense"[..], b"FHREC\0\0\x03", b"FHREC\0\0\x02\xff\xff\xff\xffx"] {
            assert!(RecordingReader::new(bad).is_err());
        }
    }
}
