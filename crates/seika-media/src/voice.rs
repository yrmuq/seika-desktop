// Voice notes share the same 48 kHz capture processing and playout devices as calls.
use super::*;
use ogg::{
    PacketReader,
    PacketWriteEndInfo::{EndPage, EndStream, NormalPacket},
    PacketWriter,
};
use opus::{Application, Channels, Decoder, Encoder};
use std::io::{Cursor, Error as IoError, Result as IoResult};

const FRAME: usize = 960;
const LIMIT: usize = 48_000 * 1800;
const SERIAL: u32 = 1;

struct Mux {
    codec: Encoder,
    writer: PacketWriter<'static, Vec<u8>>,
    pending: Vec<i16>,
    samples: usize,
    skip: usize,
}

impl Mux {
    fn new() -> IoResult<Self> {
        let mut codec =
            Encoder::new(48000, Channels::Mono, Application::Voip).map_err(IoError::other)?;
        codec
            .set_bitrate(opus::Bitrate::Bits(48000))
            .map_err(IoError::other)?;
        let skip = codec.get_lookahead().map_err(IoError::other)? as u16;
        let mut writer = PacketWriter::new(Vec::new());
        let mut header = b"OpusHead\x01\x01".to_vec();
        header.extend(skip.to_le_bytes());
        header.extend(48000u32.to_le_bytes());
        header.extend([0; 3]);
        writer.write_packet(header, SERIAL, EndPage, 0)?;
        writer.write_packet(
            b"OpusTags\x05\0\0\0Seika\0\0\0\0".to_vec(),
            SERIAL,
            EndPage,
            0,
        )?;
        Ok(Self {
            codec,
            writer,
            pending: Vec::new(),
            samples: 0,
            skip: usize::from(skip),
        })
    }
    fn push(&mut self, stereo: &[i16]) -> IoResult<()> {
        self.pending.extend(
            stereo
                .as_chunks::<2>().0.iter()
                .map(|p| ((i32::from(p[0]) + i32::from(p[1])) / 2) as i16),
        );
        while self.pending.len() >= FRAME {
            self.packet(None)?;
        }
        Ok(())
    }
    fn packet(&mut self, end: Option<usize>) -> IoResult<()> {
        let encoded = self
            .codec
            .encode_vec(&self.pending[..FRAME], 4000)
            .map_err(IoError::other)?;
        self.pending.drain(..FRAME);
        self.samples += FRAME;
        let kind = if end.is_some() {
            EndStream
        } else if self.samples.is_multiple_of(48000) {
            EndPage
        } else {
            NormalPacket
        };
        self.writer
            .write_packet(encoded, SERIAL, kind, end.unwrap_or(self.samples) as u64)
    }
    fn finish(mut self) -> IoResult<Vec<u8>> {
        let len = self.samples + self.pending.len();
        if len == 0 {
            return Err(IoError::other("empty recording"));
        }
        let end = len + self.skip;
        self.pending
            .resize((end - self.samples).next_multiple_of(FRAME), 0);
        while self.pending.len() > FRAME {
            self.packet(None)?;
        }
        self.packet(Some(end))?;
        Ok(self.writer.into_inner())
    }
}

pub async fn record(audio: AudioSettings, stop: Arc<AtomicBool>) -> IoResult<Vec<u8>> {
    let mut mux = Mux::new()?;
    let (tx, mut rx) = tokio::sync::mpsc::channel(32);
    let (mic, thread) = start_capture(
        stop.clone(),
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicU32::new(audio.mic_volume_percent.into())),
        Arc::new(AtomicU8::new(audio.noise_suppression_level)),
        Arc::new(AtomicU8::new(audio.click_suppression)),
        Arc::new(AtomicBool::new(false)),
        tx,
    );
    let result = async {
        while !stop.load(Ordering::Relaxed) && mux.samples < LIMIT {
            match tokio::time::timeout(Duration::from_secs(3), rx.recv()).await {
                Ok(Some(pcm)) => mux.push(&pcm)?,
                _ if stop.load(Ordering::Relaxed) => break,
                _ => return Err(IoError::other("capture unavailable")),
            }
        }
        mux.finish()
    }
    .await;
    stop.store(true, Ordering::Relaxed);
    drop(mic);
    drop(rx);
    if let Some(t) = thread {
        let _ = tokio::task::spawn_blocking(move || t.join()).await;
    }
    result
}

struct Reader {
    packets: PacketReader<Cursor<Vec<u8>>>,
    serial: u32,
    skip: usize,
    codec: Decoder,
    total: usize,
    done: bool,
}
impl Reader {
    fn open(data: Vec<u8>) -> IoResult<Self> {
        let mut packets = PacketReader::new(Cursor::new(data));
        let head = packets.read_packet_expected().map_err(IoError::other)?;
        let tags = packets.read_packet_expected().map_err(IoError::other)?;
        if head.data.len() < 19
            || !head.data.starts_with(b"OpusHead")
            || !matches!(head.data[9], 1 | 2)
            || head.data[18] != 0
            || !tags.data.starts_with(b"OpusTags")
            || tags.stream_serial() != head.stream_serial()
        {
            return Err(IoError::other("invalid Opus headers"));
        }
        Ok(Self {
            packets,
            serial: head.stream_serial(),
            skip: u16::from_le_bytes([head.data[10], head.data[11]]) as usize,
            codec: Decoder::new(48000, Channels::Mono).map_err(IoError::other)?,
            total: 0,
            done: false,
        })
    }
    fn next(&mut self, pcm: &mut [i16]) -> IoResult<Option<std::ops::Range<usize>>> {
        if self.done {
            return Ok(None);
        }
        let Some(p) = self.packets.read_packet().map_err(IoError::other)? else {
            return Ok(None);
        };
        if p.stream_serial() != self.serial || self.total > LIMIT + 48000 || p.data.is_empty() {
            return Err(IoError::other("invalid Opus stream"));
        }
        let count = self
            .codec
            .decode(&p.data, pcm, false)
            .map_err(IoError::other)?;
        self.done = p.last_in_stream();
        let end = if self.done {
            count.min((p.absgp_page() as usize).saturating_sub(self.total))
        } else {
            count
        };
        self.total += count;
        let start = end.min(self.skip);
        self.skip = self.skip.saturating_sub(count);
        Ok(Some(start..end))
    }
}
pub async fn play(data: Vec<u8>, stop: Arc<AtomicBool>) -> IoResult<()> {
    let mut reader = Reader::open(data)?;
    let mixer = Arc::new(Mutex::new(HashMap::new()));
    let output = start_audio_playout(mixer.clone(), Arc::new(AtomicU32::new(100)), stop.clone());
    let result = async {
        let mut pcm = [0; 5760];
        let mut waiting = 0;
        while !stop.load(Ordering::Relaxed) {
            let queued = mixer
                .lock()
                .map_err(|_| IoError::other("playout"))?
                .values()
                .map(|b| b.frames.len())
                .sum::<usize>();
            if queued > 2880 || reader.done && queued > 0 {
                tokio::time::sleep(Duration::from_millis(8)).await;
                waiting += 1;
                if waiting > 400 {
                    return Err(IoError::other("playout unavailable"));
                }
                continue;
            }
            waiting = 0;
            let Some(samples) = reader.next(&mut pcm)? else {
                break;
            };
            let mut tracks = mixer.lock().map_err(|_| IoError::other("playout"))?;
            let buffer = tracks
                .entry(String::new())
                .or_insert_with(AudioTrackBuffer::new);
            buffer.frames.extend(pcm[samples].iter().map(|&v| [v, v]));
            buffer.primed = true;
        }
        Ok(())
    }
    .await;
    stop.store(true, Ordering::Relaxed);
    output.shutdown().await;
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip_preserves_duration_and_audio() {
        for n in [480, 960, 1800, 48510] {
            let input: Vec<_> = (0..n)
                .flat_map(|i| [((i as f32 * 0.062).sin() * 14000.) as i16; 2])
                .collect();
            let mut mux = Mux::new().unwrap();
            for chunk in input.chunks(960) {
                mux.push(chunk).unwrap();
            }
            let mut reader = Reader::open(mux.finish().unwrap()).unwrap();
            let mut pcm = [0; 5760];
            let mut output = vec![];
            while let Some(range) = reader.next(&mut pcm).unwrap() {
                output.extend_from_slice(&pcm[range]);
            }
            assert_eq!(output.len(), n);
            assert!(output.iter().any(|v| v.unsigned_abs() > 3000));
        }
        assert!(Reader::open(vec![0; 64]).is_err());
    }
}
