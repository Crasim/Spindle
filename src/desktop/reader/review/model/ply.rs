//! Polygon PLY. Handle common Blender/CAD scalar attributes and indexed faces.
use super::*;
#[derive(Clone, Copy)]
enum Scalar {
    U8,
    I8,
    U16,
    I16,
    U32,
    I32,
    F32,
    F64,
}
impl Scalar {
    fn parse(s: &str) -> Result<Self> {
        use Scalar::*;
        Ok(match s {
            "uchar" | "uint8" => U8,
            "char" | "int8" => I8,
            "ushort" | "uint16" => U16,
            "short" | "int16" => I16,
            "uint" | "uint32" => U32,
            "int" | "int32" => I32,
            "float" | "float32" => F32,
            "double" | "float64" => F64,
            _ => bail!("Unknown PLY scalar"),
        })
    }
}
enum Input<'a> {
    Text(std::str::SplitWhitespace<'a>),
    Binary(&'a [u8]),
}
impl Input<'_> {
    fn number(&mut self, kind: Scalar) -> Result<f64> {
        let Self::Binary(buf) = self else {
            let Self::Text(tokens) = self else {
                unreachable!()
            };
            return Ok(tokens.next().context("Incomplete PLY")?.parse()?);
        };
        macro_rules! field {
            ($ty:ty) => {{
                let (a, b) = buf
                    .split_at_checked(std::mem::size_of::<$ty>())
                    .context("Truncated PLY")?;
                *buf = b;
                <$ty>::from_le_bytes(a.try_into()?) as f64
            }};
        }
        use Scalar::*;
        Ok(match kind {
            U8 => field!(u8),
            I8 => field!(i8),
            U16 => field!(u16),
            I16 => field!(i16),
            U32 => field!(u32),
            I32 => field!(i32),
            F32 => field!(f32),
            F64 => field!(f64),
        })
    }
    fn index(&mut self, kind: Scalar) -> Result<usize> {
        let x = self.number(kind)?;
        ensure!(x >= 0. && x.fract() == 0., "Invalid PLY index");
        Ok(x as usize)
    }
}

pub(super) fn parse(mut bytes: &[u8]) -> Result<Mesh> {
    let mut fields = vec![];
    let (mut binary, mut faces, mut n, mut indices) = (None, 0, 0, None);
    let mut remaining = 64_000usize;
    loop {
        let end = bytes
            .iter()
            .take(remaining)
            .position(|&b| b == b'\n')
            .context("Invalid PLY header")?;
        remaining -= end + 1;
        let line = std::str::from_utf8(&bytes[..end])?;
        bytes = &bytes[end + 1..];
        let parts = line.split_whitespace().collect::<Vec<_>>();
        match *parts.as_slice() {
            ["ply"] | ["comment", ..] | ["obj_info", ..] | [] => {}
            ["format", "ascii", "1.0"] => binary = Some(false),
            ["format", "binary_little_endian", "1.0"] => binary = Some(true),
            ["element", "vertex", count] if n == 0 => n = count.parse::<usize>()?,
            ["element", "face", count] if n > 0 => faces = count.parse::<usize>()?,
            ["property", kind, name] if faces == 0 && fields.len() < 32 => {
                fields.push((Scalar::parse(kind)?, name))
            }
            [
                "property",
                "list",
                size,
                index,
                "vertex_indices" | "vertex_index",
            ] if indices.is_none() => indices = Some((Scalar::parse(size)?, Scalar::parse(index)?)),
            ["end_header"] => break,
            _ => bail!(
                "Unsupported PLY layout. Export triangular faces and simple vertex attributes."
            ),
        }
    }
    ensure!(
        n > 0 && n <= MAX_FACES * 3 && faces > 0 && faces <= MAX_FACES,
        "Expected a bounded polygon mesh, not a point cloud"
    );
    let mut input = if binary.context("No PLY format")? {
        Input::Binary(bytes)
    } else {
        Input::Text(std::str::from_utf8(bytes)?.split_whitespace())
    };
    let (size, index) = indices.context("No PLY faces")?;
    let mut vertices = Vec::with_capacity(n);
    for attr in ["x", "y", "z"] {
        ensure!(
            fields.iter().any(|(_, name)| *name == attr),
            "Missing position"
        );
    }
    for _ in 0..n {
        let mut xyz = [0.; 3];
        let mut rgb = [183, 205, 218];
        for &(ty, name) in &fields {
            let x = input.number(ty)?;
            match name {
                "x" => xyz[0] = x as f32,
                "y" => xyz[1] = x as f32,
                "z" => xyz[2] = x as f32,
                "red" => rgb[0] = x as u8,
                "green" => rgb[1] = x as u8,
                "blue" => rgb[2] = x as u8,
                _ => {}
            }
        }
        vertices.push((xyz, rgb));
    }
    let mut mesh = Mesh::default();
    for _ in 0..faces {
        let k = input.index(size)?;
        ensure!(
            (3..=8192).contains(&k) && k - 2 <= MAX_FACES - mesh.faces.len(),
            "Invalid face length"
        );
        let mut take = || -> Result<_> {
            vertices
                .get(input.index(index)?)
                .copied()
                .context("Invalid face index")
        };
        let a = take()?;
        let mut b = take()?;
        for _ in 2..k {
            let c = take()?;
            let color = std::array::from_fn(|i| {
                ((a.1[i] as u16 + b.1[i] as u16 + c.1[i] as u16) / 3) as u8
            });
            mesh.faces.push(Face {
                xyz: [a.0, b.0, c.0],
                color,
                surface: None,
            });
            b = c;
        }
    }
    mesh.fit()?;
    Ok(mesh)
}
