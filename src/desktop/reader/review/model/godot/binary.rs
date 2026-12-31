//! Data-only Godot 4 binary subset. Never deserialize a live Resource or resolve a script.
use anyhow::{Context, Result, bail, ensure};
use std::{collections::BTreeMap, io::Read};

struct Reader<'a> {
    bytes: &'a [u8],
    budget: usize,
}
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (head, tail) = self
            .bytes
            .split_at_checked(n)
            .context("Truncated resource")?;
        self.bytes = tail;
        Ok(head)
    }
    fn u32(&mut self) -> Result<usize> {
        Ok(super::word(self.take(4)?) as usize)
    }
    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into()?))
    }
    fn text(&mut self) -> Result<&'a str> {
        let n = self.u32()?;
        Ok(std::str::from_utf8(self.take(n)?)?.trim_end_matches('\0'))
    }
    fn count(&mut self) -> Result<usize> {
        let n = self.u32()? & 0x7fff_ffff;
        self.budget = self
            .budget
            .checked_sub(n)
            .context("Too many resource fields")?;
        Ok(n)
    }
    fn variant(&mut self, depth: u8) -> Result<Val<'a>> {
        ensure!(depth < 16, "Nested resource too deep");
        let kind = self.u32()?;
        Ok(match kind {
            1 => Val::Empty,
            2 | 3 => Val::Num(self.u32()? as u64),
            4 => Val::Float(f32::from_bits(self.u32()? as u32)),
            5 | 44 => Val::Text(self.text()?),
            10 | 11 | 12 | 13 | 14 | 15 | 16 | 17 | 20 | 50 => {
                let len = match kind {
                    10 => 8,
                    12 => 12,
                    15 => 24,
                    16 => 36,
                    17 => 48,
                    _ => 16,
                };
                Val::Bytes(self.take(len)?)
            }
            24 => match self.u32()? {
                0 => Val::Empty,
                2 => Val::Link(self.u32()?),
                3 => {
                    self.u32()?;
                    Val::Empty
                }
                _ => bail!("Unsupported resource link"),
            },
            26 => {
                let mut map = BTreeMap::new();
                for _ in 0..self.count()? {
                    let k = self.variant(depth + 1)?;
                    let v = self.variant(depth + 1)?;
                    if let Val::Text(key) = k {
                        map.insert(key, v);
                    }
                }
                Val::Map(map)
            }
            30 => Val::List(
                (0..self.count()?)
                    .map(|_| self.variant(depth + 1))
                    .collect::<Result<_>>()?,
            ),
            31 => {
                let len = self.u32()?;
                let data = self.take(len)?;
                self.take((4 - len % 4) % 4)?;
                Val::Bytes(data)
            }
            32 => {
                let len = self.u32()?;
                Val::Bytes(self.take(len.checked_mul(4).context("Invalid array size")?)?)
            }
            34 => Val::List(
                (0..self.count()?)
                    .map(|_| Ok(Val::Text(self.text()?)))
                    .collect::<Result<_>>()?,
            ),
            40 => Val::Num(self.u64()?),
            41 => Val::Float(f64::from_bits(self.u64()?) as f32),
            _ => bail!("Unsupported Godot value type {kind}"),
        })
    }
}

pub(super) enum Val<'a> {
    Empty,
    Num(u64),
    Float(f32),
    Text(&'a str),
    Link(usize),
    Bytes(&'a [u8]),
    List(Vec<Val<'a>>),
    Map(BTreeMap<&'a str, Val<'a>>),
}
impl<'a> Val<'a> {
    pub fn field(&self, key: &str) -> &Self {
        if let Self::Map(m) = self {
            m.get(key).unwrap_or(&Val::Empty)
        } else {
            &Val::Empty
        }
    }
    pub fn list(&self) -> &[Self] {
        if let Self::List(l) = self { l } else { &[] }
    }
    pub fn data(&self) -> &'a [u8] {
        if let Self::Bytes(b) = self { b } else { &[] }
    }
    pub fn name(&self) -> &'a str {
        if let Self::Text(s) = self { s } else { "" }
    }
    pub fn num(&self) -> usize {
        if let Self::Num(n) = self {
            *n as usize
        } else {
            0
        }
    }
    pub fn link<'r>(&self, resources: &'r [Resource<'a>]) -> Option<&'r Resource<'a>> {
        if let Self::Link(i) = self {
            resources.get(*i)
        } else {
            None
        }
    }
}
pub(super) struct Resource<'a> {
    pub kind: &'a str,
    pub props: Val<'a>,
}

pub(super) fn resources(data: &[u8], base: usize) -> Result<Vec<Resource<'_>>> {
    let mut r = Reader {
        bytes: data,
        budget: 150_000,
    };
    ensure!(
        r.u32()? == 0 && r.u32()? == 0 && r.u32()? == 4,
        "Requires a little-endian Godot 4 resource"
    );
    r.u32()?;
    ensure!(r.u32()? <= 6, "Unknown Godot binary format version");
    ensure!(
        matches!(r.text()?, "PackedScene" | "ArrayMesh"),
        "This Godot resource is not a saved mesh or scene"
    );
    r.take(8)?;
    let flags = r.u32()?;
    ensure!(flags & 4 == 0, "Double precision geometry unavailable");
    r.take(8)?;
    if flags & 8 != 0 {
        r.text()?;
    }
    r.take(44)?;
    let names = (0..r.count()?)
        .map(|_| r.text())
        .collect::<Result<Vec<_>>>()?;
    for _ in 0..r.count()? {
        r.text()?;
        r.text()?;
        if flags & 2 != 0 {
            r.take(8)?;
        }
    }
    let mut starts = vec![];
    for _ in 0..r.count()? {
        r.text()?;
        let offset = usize::try_from(r.u64()?)?
            .checked_sub(base)
            .context("Invalid resource offset")?;
        ensure!(
            offset < data.len() && starts.last().is_none_or(|p| *p < offset),
            "Invalid resource table"
        );
        starts.push(offset);
    }
    starts.push(data.len());
    let mut out = vec![];
    for bounds in starts.windows(2) {
        r.bytes = &data[bounds[0]..bounds[1]];
        let kind = r.text()?;
        let mut map = BTreeMap::new();
        if matches!(
            kind,
            "PackedScene" | "ArrayMesh" | "Image" | "ImageTexture" | "StandardMaterial3D"
        ) {
            for _ in 0..r.count()? {
                let name = *names.get(r.u32()?).context("Missing property name")?;
                map.insert(name, r.variant(0)?);
            }
        }
        out.push(Resource {
            kind,
            props: Val::Map(map),
        });
    }
    Ok(out)
}

// Godot compresses independent blocks. Validate the frame size before the decoder
// allocates its window, and cap both the directory and the full decoded bytes.
pub(super) fn decompress(bytes: &[u8]) -> Result<Vec<u8>> {
    use ruzstd::decoding::{FrameDecoder, StreamingDecoder};
    let mut r = Reader { bytes, budget: 0 };
    ensure!(
        r.u32()? == 2,
        "Only Zstandard-compressed Godot resources are supported"
    );
    let block = r.u32()?;
    let size = r.u32()?;
    ensure!(
        (1024..=1_048_576).contains(&block) && size <= super::MAX_SIZE as usize,
        "Resource too large"
    );
    let lengths = r.take((size / block + 1) * 4)?;
    let mut out = Vec::with_capacity(size);
    let mut decoder = FrameDecoder::new();
    for len in lengths.chunks_exact(4) {
        let part = r.take(super::word(len) as usize)?;
        let expected = block.min(size - out.len());
        if expected == 0 {
            break;
        }
        ensure!(
            part.len() >= 6 && part.starts_with(b"\x28\xb5\x2f\xfd") && part[4] & 0x23 == 0x20,
            "Unsupported Zstandard frame"
        );
        let advertised = match part[4] >> 6 {
            0 => part[5] as usize,
            1 => {
                256 + u16::from_le_bytes(part.get(5..7).context("Short frame")?.try_into()?)
                    as usize
            }
            2 => super::word(part.get(5..9).context("Short frame")?) as usize,
            _ => bail!("Oversized frame"),
        };
        ensure!(advertised == expected, "Invalid compressed block size");
        let frame = StreamingDecoder::new_with_decoder(part, &mut decoder)?;
        let n = frame.take((expected + 1) as u64).read_to_end(&mut out)?;
        ensure!(n == expected, "Incomplete Godot block");
    }
    Ok(out)
}
