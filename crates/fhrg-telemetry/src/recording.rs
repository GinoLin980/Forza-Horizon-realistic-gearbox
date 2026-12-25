//! Telemetry recordings: raw datagrams with their arrival time.
//!
//! Users can attach a recording to a bug report and it replays bit-for-bit in
//! the test bench. Format: the magic, then `u32 millis, u16 len, len bytes`
//! per datagram, little endian.

use std::io::{self, Read, Write};

const MAGIC: &[u8; 8] = b"FHREC\0\0\x01";

pub struct RecordingWriter<W: Write> {
    out: W,
}

impl<W: Write> RecordingWriter<W> {
    pub fn new(mut out: W) -> io::Result<Self> {
        out.write_all(MAGIC)?;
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
}

impl<R: Read> RecordingReader<R> {
    pub fn new(mut input: R) -> io::Result<Self> {
        let mut magic = [0; 8];
        input.read_exact(&mut magic)?;
        if &magic != MAGIC {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "not an FHRG recording"));
        }
        Ok(Self { input })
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
        let mut w = RecordingWriter::new(Vec::new()).unwrap();
        w.push(0, b"abc").unwrap();
        w.push(16, b"").unwrap();
        let bytes = w.finish().unwrap();
        let got: Vec<_> = RecordingReader::new(&bytes[..]).unwrap().map(Result::unwrap).collect();
        assert_eq!(got, [(0, b"abc".to_vec()), (16, vec![])]);
    }

    #[test]
    fn truncated_recording_reports_an_error() {
        let mut w = RecordingWriter::new(Vec::new()).unwrap();
        w.push(0, b"abc").unwrap();
        let bytes = w.finish().unwrap();
        let mut r = RecordingReader::new(&bytes[..bytes.len() - 1]).unwrap();
        assert!(r.next().unwrap().is_err());
        assert!(RecordingReader::new(&b"nonsense"[..]).is_err());
    }
}
