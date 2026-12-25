use crate::ast::Type;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct FieldInfo {
    pub name: String,
    pub descriptor: String,
    pub ty: Type,
    pub is_static: bool,
}

#[derive(Debug, Clone)]
pub struct MethodInfo {
    pub name: String,
    pub descriptor: String,
    pub params: Vec<Type>,
    pub ret: Type,
    pub is_static: bool,
}

#[derive(Debug, Clone)]
pub struct ClassInfo {
    pub internal_name: String,
    pub super_name: Option<String>,
    pub interfaces: Vec<String>,
    pub fields: Vec<FieldInfo>,
    pub methods: Vec<MethodInfo>,
}

enum CpSource {
    Dir(PathBuf),
    Archive {
        path: PathBuf,
        is_jmod: bool,
        index: HashMap<String, ZipEntryMeta>,
    },
    JImage(JImage),
}

#[derive(Debug, Clone, Copy)]
struct ZipEntryMeta {
    compression_method: u16,
    compressed_size: u32,
    local_header_offset: u64,
}

pub struct Classpath {
    sources: Vec<CpSource>,
    cache: HashMap<String, Option<ClassInfo>>,
    builtins: HashMap<String, ClassInfo>,
}

impl Classpath {
    pub fn new(extra_paths: &[PathBuf]) -> Self {
        let mut sources = Vec::new();

        for p in extra_paths {
            Self::add_path(&mut sources, p);
        }

        // Auto-discover JDK modules (lib/modules jimage or jmods/*.jmod) from JAVA_HOME or PATH
        let jdk_home = std::env::var("JAVA_HOME")
            .ok()
            .map(PathBuf::from)
            .or_else(discover_java_home);
        if let Some(home) = jdk_home {
            Self::add_jdk_home(&mut sources, &home);
        }

        Self {
            sources,
            cache: HashMap::new(),
            builtins: build_jdk_builtins(),
        }
    }

    fn add_jdk_home(sources: &mut Vec<CpSource>, home: &Path) {
        let jimage_path = home.join("lib").join("modules");
        if jimage_path.is_file() {
            if let Some(img) = JImage::open(&jimage_path) {
                sources.push(CpSource::JImage(img));
                return;
            }
        }
        let jmods_dir = home.join("jmods");
        Self::add_jmods_dir(sources, &jmods_dir);
    }

    fn add_jmods_dir(sources: &mut Vec<CpSource>, jmods_dir: &Path) {
        if !jmods_dir.is_dir() {
            return;
        }
        // Prioritize java.base.jmod first
        let base = jmods_dir.join("java.base.jmod");
        if base.is_file() {
            Self::add_path(sources, &base);
        }
        if let Ok(entries) = fs::read_dir(jmods_dir) {
            let mut others: Vec<PathBuf> = entries
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| {
                    p.extension().and_then(|s| s.to_str()) == Some("jmod")
                        && p.file_name().and_then(|s| s.to_str()) != Some("java.base.jmod")
                })
                .collect();
            others.sort();
            for p in others {
                Self::add_path(sources, &p);
            }
        }
    }

    fn add_path(sources: &mut Vec<CpSource>, p: &Path) {
        if p.is_dir() {
            sources.push(CpSource::Dir(p.to_path_buf()));
        } else if p.is_file() {
            let ext = p
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if ext == "jar" || ext == "zip" || ext == "jmod" {
                let is_jmod = ext == "jmod";
                if let Ok(bytes) = fs::read(p) {
                    if let Some(index) = index_zip_archive(&bytes, is_jmod) {
                        sources.push(CpSource::Archive {
                            path: p.to_path_buf(),
                            is_jmod,
                            index,
                        });
                    }
                }
            } else if let Some(img) = JImage::open(p) {
                sources.push(CpSource::JImage(img));
            }
        }
    }

    pub fn load_class(&mut self, internal_name: &str) -> Option<ClassInfo> {
        if let Some(cached) = self.cache.get(internal_name) {
            return cached.clone();
        }

        let class_rel = format!("{}.class", internal_name);
        let jmod_rel = format!("classes/{}.class", internal_name);

        let mut loaded: Option<ClassInfo> = None;
        for src in &mut self.sources {
            let raw_bytes = match src {
                CpSource::Dir(dir) => fs::read(dir.join(&class_rel)).ok(),
                CpSource::Archive {
                    path,
                    is_jmod,
                    index,
                } => {
                    let key = if *is_jmod { &jmod_rel } else { &class_rel };
                    index.get(key).and_then(|meta| {
                        let archive_bytes = fs::read(path).ok()?;
                        extract_zip_entry(&archive_bytes, *meta, *is_jmod)
                    })
                }
                CpSource::JImage(img) => img.load_class_bytes(internal_name),
            };
            if let Some(bytes) = raw_bytes {
                if let Some(info) = parse_class_header(&bytes) {
                    loaded = Some(info);
                    break;
                }
            }
        }

        if loaded.is_none() {
            if let Some(b) = self.builtins.get(internal_name) {
                loaded = Some(b.clone());
            }
        }

        self.cache.insert(internal_name.to_string(), loaded.clone());
        loaded
    }

    pub fn resolve_field(
        &mut self,
        class_name: &str,
        field_name: &str,
        is_static: bool,
    ) -> Option<FieldInfo> {
        let mut cur = Some(class_name.to_string());
        let mut visited = 0usize;
        while let Some(cname) = cur {
            if visited > 32 {
                break;
            }
            visited += 1;
            let info = self.load_class(&cname)?;
            if let Some(f) = info
                .fields
                .iter()
                .find(|f| f.name == field_name && f.is_static == is_static)
            {
                return Some(f.clone());
            }
            cur = info.super_name.clone();
        }
        None
    }

    pub fn resolve_method(
        &mut self,
        class_name: &str,
        method_name: &str,
        arg_types: &[Type],
        is_static: bool,
    ) -> Option<MethodInfo> {
        let mut queue = vec![class_name.to_string()];
        let mut visited = Vec::new();
        let mut candidates = Vec::new();

        while let Some(cname) = queue.pop() {
            if visited.contains(&cname) || visited.len() > 64 {
                continue;
            }
            visited.push(cname.clone());
            if let Some(info) = self.load_class(&cname) {
                for m in &info.methods {
                    if m.name == method_name
                        && m.is_static == is_static
                        && m.params.len() == arg_types.len()
                    {
                        candidates.push(m.clone());
                    }
                }
                for iface in info.interfaces.iter().rev() {
                    queue.push(iface.clone());
                }
                if let Some(sup) = info.super_name {
                    queue.push(sup);
                }
            }
        }

        // 1. Exact parameter match
        if let Some(exact) = candidates.iter().find(|m| m.params == arg_types) {
            return Some(exact.clone());
        }

        // 2. Compatible reference/assignability match (e.g. STR -> OBJ, REF<T> -> OBJ, STR -> CharSequence)
        for m in &candidates {
            if m.params
                .iter()
                .zip(arg_types.iter())
                .all(|(param, arg)| self.is_assignable(arg, param))
            {
                return Some(m.clone());
            }
        }

        None
    }

    pub fn is_assignable(&mut self, src: &Type, dst: &Type) -> bool {
        if src == dst {
            return true;
        }
        if matches!(dst, Type::Obj) && src.is_ref() {
            return true;
        }
        if let (Some(src_cls), Some(dst_cls)) = (src.cp_class_name(), dst.cp_class_name()) {
            if src_cls == dst_cls {
                return true;
            }
            // Check superclass/interface chain of src_cls
            let mut stack = vec![src_cls];
            let mut seen = Vec::new();
            while let Some(c) = stack.pop() {
                if seen.contains(&c) || seen.len() > 32 {
                    continue;
                }
                seen.push(c.clone());
                if c == dst_cls {
                    return true;
                }
                if let Some(info) = self.load_class(&c) {
                    if let Some(sup) = info.super_name {
                        stack.push(sup);
                    }
                    for iface in info.interfaces {
                        stack.push(iface);
                    }
                }
            }
        }
        false
    }
}

fn discover_java_home() -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let java_bin = dir.join("java");
        if java_bin.is_file() {
            let resolved = fs::canonicalize(&java_bin).unwrap_or(java_bin);
            if let Some(bin_dir) = resolved.parent() {
                if let Some(home) = bin_dir.parent() {
                    if home.join("lib").join("modules").is_file() || home.join("jmods").is_dir() {
                        return Some(home.to_path_buf());
                    }
                }
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Lightweight pure-Rust JDK 9+ jimage (`lib/modules`) reader
// ---------------------------------------------------------------------------

const JIMAGE_MAGIC: u32 = 0xCAFE_DADA;
const JIMAGE_HASH_MULTIPLIER: u32 = 0x0100_0193;
const JIMAGE_COMPRESSED_MAGIC: u32 = 0xCAFE_FAFA;

struct JImage {
    file: File,
    little_endian: bool,
    table_length: usize,
    redirect_table: Vec<i32>,
    offsets_table: Vec<u32>,
    locations: Vec<u8>,
    strings: Vec<u8>,
    resources_base: u64,
}

#[derive(Debug, Default)]
struct JImageLocation {
    module_off: usize,
    parent_off: usize,
    base_off: usize,
    ext_off: usize,
    content_offset: u64,
    compressed_size: u64,
    uncompressed_size: u64,
}

impl JImage {
    fn open(path: &Path) -> Option<Self> {
        let mut file = File::open(path).ok()?;
        let mut hdr = [0u8; 28];
        file.read_exact(&mut hdr).ok()?;

        let little_endian = if u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) == JIMAGE_MAGIC
        {
            true
        } else if u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) == JIMAGE_MAGIC {
            false
        } else {
            return None;
        };

        let read_u32 = |off: usize| -> u32 {
            let b = [hdr[off], hdr[off + 1], hdr[off + 2], hdr[off + 3]];
            if little_endian {
                u32::from_le_bytes(b)
            } else {
                u32::from_be_bytes(b)
            }
        };

        let version = read_u32(4);
        let major = version >> 16;
        if major != 1 {
            return None;
        }
        let table_length = read_u32(16) as usize;
        let locations_size = read_u32(20) as usize;
        let strings_size = read_u32(24) as usize;
        if table_length == 0 {
            return None;
        }

        let mut redirect_raw = vec![0u8; table_length * 4];
        file.read_exact(&mut redirect_raw).ok()?;
        let redirect_table: Vec<i32> = redirect_raw
            .chunks_exact(4)
            .map(|c| {
                let b = [c[0], c[1], c[2], c[3]];
                if little_endian {
                    i32::from_le_bytes(b)
                } else {
                    i32::from_be_bytes(b)
                }
            })
            .collect();

        let mut offsets_raw = vec![0u8; table_length * 4];
        file.read_exact(&mut offsets_raw).ok()?;
        let offsets_table: Vec<u32> = offsets_raw
            .chunks_exact(4)
            .map(|c| {
                let b = [c[0], c[1], c[2], c[3]];
                if little_endian {
                    u32::from_le_bytes(b)
                } else {
                    u32::from_be_bytes(b)
                }
            })
            .collect();

        let mut locations = vec![0u8; locations_size];
        file.read_exact(&mut locations).ok()?;

        let mut strings = vec![0u8; strings_size];
        file.read_exact(&mut strings).ok()?;

        let resources_base =
            28 + (table_length as u64) * 8 + (locations_size as u64) + (strings_size as u64);

        Some(Self {
            file,
            little_endian,
            table_length,
            redirect_table,
            offsets_table,
            locations,
            strings,
            resources_base,
        })
    }

    fn get_string(&self, off: usize) -> &str {
        if off >= self.strings.len() {
            return "";
        }
        let slice = &self.strings[off..];
        let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
        std::str::from_utf8(&slice[..end]).unwrap_or("")
    }

    fn decode_location(&self, off: usize) -> Option<JImageLocation> {
        if off >= self.locations.len() {
            return None;
        }
        let mut loc = JImageLocation::default();
        let mut pos = off;
        while pos < self.locations.len() {
            let data = self.locations[pos];
            pos += 1;
            if data == 0 {
                break;
            }
            let kind = data >> 3;
            let len = ((data & 0x07) as usize) + 1;
            if pos + len > self.locations.len() {
                return None;
            }
            let mut val: u64 = 0;
            for &b in &self.locations[pos..pos + len] {
                val = (val << 8) | (b as u64);
            }
            pos += len;
            match kind {
                1 => loc.module_off = val as usize,
                2 => loc.parent_off = val as usize,
                3 => loc.base_off = val as usize,
                4 => loc.ext_off = val as usize,
                5 => loc.content_offset = val,
                6 => loc.compressed_size = val,
                7 => loc.uncompressed_size = val,
                _ => {}
            }
        }
        Some(loc)
    }

    fn location_full_path(&self, loc: &JImageLocation) -> String {
        let mut out = String::new();
        let module = self.get_string(loc.module_off);
        if !module.is_empty() {
            out.push('/');
            out.push_str(module);
        }
        let parent = self.get_string(loc.parent_off);
        if !parent.is_empty() {
            out.push('/');
            out.push_str(parent);
        }
        let base = self.get_string(loc.base_off);
        out.push('/');
        out.push_str(base);
        let ext = self.get_string(loc.ext_off);
        if !ext.is_empty() {
            out.push('.');
            out.push_str(ext);
        }
        out
    }

    fn find_location(&self, full_path: &str) -> Option<JImageLocation> {
        let idx = (jimage_hash(full_path.as_bytes(), JIMAGE_HASH_MULTIPLIER) as usize)
            % self.table_length;
        let redirect = *self.redirect_table.get(idx)?;
        let slot = if redirect == 0 {
            return None;
        } else if redirect < 0 {
            (-1 - redirect) as usize
        } else {
            (jimage_hash(full_path.as_bytes(), redirect as u32) as usize) % self.table_length
        };
        let loc_off = *self.offsets_table.get(slot)? as usize;
        let loc = self.decode_location(loc_off)?;
        if self.location_full_path(&loc) == full_path {
            Some(loc)
        } else {
            None
        }
    }

    fn read_resource(&mut self, loc: &JImageLocation) -> Option<Vec<u8>> {
        let offset = self.resources_base.checked_add(loc.content_offset)?;
        self.file.seek(SeekFrom::Start(offset)).ok()?;
        if loc.compressed_size == 0 {
            let mut buf = vec![0u8; loc.uncompressed_size as usize];
            self.file.read_exact(&mut buf).ok()?;
            return Some(buf);
        }
        let mut raw = vec![0u8; loc.compressed_size as usize];
        self.file.read_exact(&mut raw).ok()?;
        // OpenJDK Decompressor ResourceHeader (big-endian):
        // u32 magic (0xCAFEFAFA), u32 size, u32 uncompressed_size,
        // u32 decompressor_name_offset, u32 content_offset, u8 is_terminal
        if raw.len() >= 21
            && u32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]) == JIMAGE_COMPRESSED_MAGIC
        {
            let name_off = u32::from_be_bytes([raw[12], raw[13], raw[14], raw[15]]) as usize;
            let decomp_name = self.get_string(name_off);
            let payload = &raw[21..];
            if decomp_name == "zip" {
                return miniz_oxide::inflate::decompress_to_vec_zlib(payload)
                    .or_else(|_| miniz_oxide::inflate::decompress_to_vec(payload))
                    .ok();
            }
        }
        None
    }

    fn load_class_bytes(&mut self, internal_name: &str) -> Option<Vec<u8>> {
        // Fast path: java.base covers the vast majority of JDK classes
        let base_path = format!("/java.base/{}.class", internal_name);
        if let Some(loc) = self.find_location(&base_path) {
            return self.read_resource(&loc);
        }

        // General path: query `/packages/<dotted.pkg>` to locate the owning module(s)
        let slash = internal_name.rfind('/')?;
        let pkg = internal_name[..slash].replace('/', ".");
        let pkg_path = format!("/packages/{}", pkg);
        let pkg_loc = self.find_location(&pkg_path)?;
        let pkg_data = self.read_resource(&pkg_loc)?;

        let mut modules = Vec::new();
        for pair in pkg_data.chunks_exact(8) {
            let mod_off_bytes = [pair[4], pair[5], pair[6], pair[7]];
            let mod_off = if self.little_endian {
                u32::from_le_bytes(mod_off_bytes) as usize
            } else {
                u32::from_be_bytes(mod_off_bytes) as usize
            };
            let m = self.get_string(mod_off);
            if !m.is_empty() && m != "java.base" {
                modules.push(m.to_string());
            }
        }

        for m in modules {
            let p = format!("/{}/{}.class", m, internal_name);
            if let Some(loc) = self.find_location(&p) {
                if let Some(bytes) = self.read_resource(&loc) {
                    return Some(bytes);
                }
            }
        }
        None
    }
}

fn jimage_hash(bytes: &[u8], seed: u32) -> u32 {
    let mut h = seed;
    for &b in bytes {
        h = h.wrapping_mul(JIMAGE_HASH_MULTIPLIER) ^ (b as u32);
    }
    h & 0x7FFF_FFFF
}

// ---------------------------------------------------------------------------
// Lightweight pure-Rust ZIP / JMOD central-directory reader
// ---------------------------------------------------------------------------

fn read_u16_le(b: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*b.get(off)?, *b.get(off + 1)?]))
}

fn read_u32_le(b: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes([
        *b.get(off)?,
        *b.get(off + 1)?,
        *b.get(off + 2)?,
        *b.get(off + 3)?,
    ]))
}

fn zip_base_offset(bytes: &[u8], is_jmod: bool) -> usize {
    if is_jmod && bytes.len() >= 4 && &bytes[0..2] == b"JM" {
        4
    } else {
        0
    }
}

fn index_zip_archive(bytes: &[u8], is_jmod: bool) -> Option<HashMap<String, ZipEntryMeta>> {
    let base = zip_base_offset(bytes, is_jmod);
    let data = bytes.get(base..)?;
    if data.len() < 22 {
        return None;
    }

    // Locate End of Central Directory record (PK\x05\x06) scanning backwards up to 65557 bytes
    let search_start = data.len().saturating_sub(65557);
    let mut eocd_off = None;
    for i in (search_start..=data.len() - 22).rev() {
        if &data[i..i + 4] == b"PK\x05\x06" {
            eocd_off = Some(i);
            break;
        }
    }
    let eocd = eocd_off?;
    let total_entries = read_u16_le(data, eocd + 10)? as usize;
    let cd_size = read_u32_le(data, eocd + 12)? as usize;
    let cd_offset = read_u32_le(data, eocd + 16)? as usize;

    if cd_offset + cd_size > data.len() {
        return None;
    }

    let mut map = HashMap::with_capacity(total_entries);
    let mut pos = cd_offset;
    for _ in 0..total_entries {
        if pos + 46 > data.len() || &data[pos..pos + 4] != b"PK\x01\x02" {
            break;
        }
        let method = read_u16_le(data, pos + 10)?;
        let comp_size = read_u32_le(data, pos + 20)?;
        let name_len = read_u16_le(data, pos + 28)? as usize;
        let extra_len = read_u16_le(data, pos + 30)? as usize;
        let comment_len = read_u16_le(data, pos + 32)? as usize;
        let local_off = read_u32_le(data, pos + 42)? as u64;

        let name_start = pos + 46;
        let name_end = name_start + name_len;
        if name_end > data.len() {
            break;
        }
        if let Ok(name) = std::str::from_utf8(&data[name_start..name_end]) {
            if name.ends_with(".class") {
                map.insert(
                    name.to_string(),
                    ZipEntryMeta {
                        compression_method: method,
                        compressed_size: comp_size,
                        local_header_offset: local_off,
                    },
                );
            }
        }
        pos = name_end + extra_len + comment_len;
    }
    Some(map)
}

fn extract_zip_entry(bytes: &[u8], meta: ZipEntryMeta, is_jmod: bool) -> Option<Vec<u8>> {
    let base = zip_base_offset(bytes, is_jmod);
    let data = bytes.get(base..)?;
    let off = meta.local_header_offset as usize;
    if off + 30 > data.len() || &data[off..off + 4] != b"PK\x03\x04" {
        return None;
    }
    let name_len = read_u16_le(data, off + 26)? as usize;
    let extra_len = read_u16_le(data, off + 28)? as usize;
    let payload_start = off + 30 + name_len + extra_len;
    let payload_end = payload_start + meta.compressed_size as usize;
    let payload = data.get(payload_start..payload_end)?;

    match meta.compression_method {
        0 => Some(payload.to_vec()),
        8 => miniz_oxide::inflate::decompress_to_vec(payload).ok(),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Lightweight JVM .class header parser (CP + fields + methods only)
// ---------------------------------------------------------------------------

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }
    fn u1(&mut self) -> Option<u8> {
        let b = *self.buf.get(self.pos)?;
        self.pos += 1;
        Some(b)
    }
    fn u2(&mut self) -> Option<u16> {
        let hi = self.u1()? as u16;
        let lo = self.u1()? as u16;
        Some((hi << 8) | lo)
    }
    fn u4(&mut self) -> Option<u32> {
        let a = self.u2()? as u32;
        let b = self.u2()? as u32;
        Some((a << 16) | b)
    }
    fn skip(&mut self, n: usize) -> Option<()> {
        if self.pos + n > self.buf.len() {
            return None;
        }
        self.pos += n;
        Some(())
    }
    fn slice(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.buf.get(self.pos..self.pos + n)?;
        self.pos += n;
        Some(s)
    }
}

#[derive(Clone)]
enum RawCp {
    Empty,
    Utf8(String),
    Class(u16),
    Other,
}

pub fn parse_method_descriptor(desc: &str) -> Option<(Vec<Type>, Type)> {
    if !desc.starts_with('(') {
        return None;
    }
    let close = desc.find(')')?;
    let param_str = &desc[1..close];
    let ret_str = &desc[close + 1..];

    let mut params = Vec::new();
    let bytes = param_str.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        while i < bytes.len() && bytes[i] == b'[' {
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        if bytes[i] == b'L' {
            let semi = param_str[i..].find(';')?;
            i = i + semi + 1;
        } else {
            i += 1;
        }
        params.push(Type::from_jvm_descriptor(&param_str[start..i])?);
    }
    let ret = Type::from_jvm_descriptor(ret_str)?;
    Some((params, ret))
}

pub fn parse_class_header(bytes: &[u8]) -> Option<ClassInfo> {
    let mut r = Reader::new(bytes);
    if r.u4()? != 0xCAFEBABE {
        return None;
    }
    let _minor = r.u2()?;
    let _major = r.u2()?;
    let cp_count = r.u2()? as usize;

    let mut cp = vec![RawCp::Empty; cp_count];
    let mut idx = 1;
    while idx < cp_count {
        let tag = r.u1()?;
        match tag {
            1 => {
                let len = r.u2()? as usize;
                let s = String::from_utf8_lossy(r.slice(len)?).into_owned();
                cp[idx] = RawCp::Utf8(s);
            }
            3 | 4 => {
                r.skip(4)?;
                cp[idx] = RawCp::Other;
            }
            5 | 6 => {
                r.skip(8)?;
                cp[idx] = RawCp::Other;
                idx += 1; // 8-byte entries consume two slots
            }
            7 => {
                let name_idx = r.u2()?;
                cp[idx] = RawCp::Class(name_idx);
            }
            8 | 16 | 19 | 20 => {
                r.skip(2)?;
                cp[idx] = RawCp::Other;
            }
            9 | 10 | 11 | 12 | 17 | 18 => {
                r.skip(4)?;
                cp[idx] = RawCp::Other;
            }
            15 => {
                r.skip(3)?;
                cp[idx] = RawCp::Other;
            }
            _ => return None,
        }
        idx += 1;
    }

    let get_utf8 = |i: u16| -> Option<String> {
        match cp.get(i as usize)? {
            RawCp::Utf8(s) => Some(s.clone()),
            _ => None,
        }
    };
    let get_class = |i: u16| -> Option<String> {
        if i == 0 {
            return None;
        }
        match cp.get(i as usize)? {
            RawCp::Class(ni) => get_utf8(*ni),
            _ => None,
        }
    };

    let _access_flags = r.u2()?;
    let this_class = get_class(r.u2()?)?;
    let super_class = get_class(r.u2()?);

    let iface_count = r.u2()? as usize;
    let mut interfaces = Vec::with_capacity(iface_count);
    for _ in 0..iface_count {
        if let Some(name) = get_class(r.u2()?) {
            interfaces.push(name);
        }
    }

    let field_count = r.u2()? as usize;
    let mut fields = Vec::with_capacity(field_count);
    for _ in 0..field_count {
        let flags = r.u2()?;
        let name = get_utf8(r.u2()?)?;
        let descriptor = get_utf8(r.u2()?)?;
        let attr_count = r.u2()? as usize;
        for _ in 0..attr_count {
            let _aname = r.u2()?;
            let alen = r.u4()? as usize;
            r.skip(alen)?;
        }
        if let Some(ty) = Type::from_jvm_descriptor(&descriptor) {
            fields.push(FieldInfo {
                name,
                descriptor,
                ty,
                is_static: (flags & 0x0008) != 0,
            });
        }
    }

    let method_count = r.u2()? as usize;
    let mut methods = Vec::with_capacity(method_count);
    for _ in 0..method_count {
        let flags = r.u2()?;
        let name = get_utf8(r.u2()?)?;
        let descriptor = get_utf8(r.u2()?)?;
        let attr_count = r.u2()? as usize;
        for _ in 0..attr_count {
            let _aname = r.u2()?;
            let alen = r.u4()? as usize;
            r.skip(alen)?;
        }
        if let Some((params, ret)) = parse_method_descriptor(&descriptor) {
            methods.push(MethodInfo {
                name,
                descriptor,
                params,
                ret,
                is_static: (flags & 0x0008) != 0,
            });
        }
    }

    Some(ClassInfo {
        internal_name: this_class,
        super_name: super_class,
        interfaces,
        fields,
        methods,
    })
}

// ---------------------------------------------------------------------------
// Built-in JDK core signatures fallback (used when no JDK jmods are present)
// ---------------------------------------------------------------------------

fn mk_method(name: &str, desc: &str, is_static: bool) -> MethodInfo {
    let (params, ret) = parse_method_descriptor(desc).expect("valid builtin descriptor");
    MethodInfo {
        name: name.to_string(),
        descriptor: desc.to_string(),
        params,
        ret,
        is_static,
    }
}

fn mk_field(name: &str, desc: &str, is_static: bool) -> FieldInfo {
    let ty = Type::from_jvm_descriptor(desc).expect("valid builtin field descriptor");
    FieldInfo {
        name: name.to_string(),
        descriptor: desc.to_string(),
        ty,
        is_static,
    }
}

fn build_jdk_builtins() -> HashMap<String, ClassInfo> {
    let mut m = HashMap::new();

    m.insert(
        "java/lang/Object".to_string(),
        ClassInfo {
            internal_name: "java/lang/Object".into(),
            super_name: None,
            interfaces: vec![],
            fields: vec![],
            methods: vec![
                mk_method("<init>", "()V", false),
                mk_method("toString", "()Ljava/lang/String;", false),
                mk_method("equals", "(Ljava/lang/Object;)Z", false),
                mk_method("hashCode", "()I", false),
                mk_method("getClass", "()Ljava/lang/Class;", false),
            ],
        },
    );

    m.insert(
        "java/lang/System".to_string(),
        ClassInfo {
            internal_name: "java/lang/System".into(),
            super_name: Some("java/lang/Object".into()),
            interfaces: vec![],
            fields: vec![
                mk_field("out", "Ljava/io/PrintStream;", true),
                mk_field("err", "Ljava/io/PrintStream;", true),
                mk_field("in", "Ljava/io/InputStream;", true),
            ],
            methods: vec![
                mk_method("currentTimeMillis", "()J", true),
                mk_method("nanoTime", "()J", true),
                mk_method("exit", "(I)V", true),
                mk_method("gc", "()V", true),
                mk_method(
                    "arraycopy",
                    "(Ljava/lang/Object;ILjava/lang/Object;II)V",
                    true,
                ),
            ],
        },
    );

    m.insert(
        "java/io/PrintStream".to_string(),
        ClassInfo {
            internal_name: "java/io/PrintStream".into(),
            super_name: Some("java/lang/Object".into()),
            interfaces: vec![],
            fields: vec![],
            methods: vec![
                mk_method("println", "()V", false),
                mk_method("println", "(Z)V", false),
                mk_method("println", "(C)V", false),
                mk_method("println", "(I)V", false),
                mk_method("println", "(J)V", false),
                mk_method("println", "(F)V", false),
                mk_method("println", "(D)V", false),
                mk_method("println", "(Ljava/lang/String;)V", false),
                mk_method("println", "(Ljava/lang/Object;)V", false),
                mk_method("print", "(Z)V", false),
                mk_method("print", "(C)V", false),
                mk_method("print", "(I)V", false),
                mk_method("print", "(J)V", false),
                mk_method("print", "(F)V", false),
                mk_method("print", "(D)V", false),
                mk_method("print", "(Ljava/lang/String;)V", false),
                mk_method("print", "(Ljava/lang/Object;)V", false),
                mk_method("flush", "()V", false),
            ],
        },
    );

    m.insert(
        "java/lang/String".to_string(),
        ClassInfo {
            internal_name: "java/lang/String".into(),
            super_name: Some("java/lang/Object".into()),
            interfaces: vec![
                "java/lang/CharSequence".into(),
                "java/lang/Comparable".into(),
            ],
            fields: vec![],
            methods: vec![
                mk_method("<init>", "()V", false),
                mk_method("<init>", "(Ljava/lang/String;)V", false),
                mk_method("length", "()I", false),
                mk_method("isEmpty", "()Z", false),
                mk_method("charAt", "(I)C", false),
                mk_method("substring", "(I)Ljava/lang/String;", false),
                mk_method("substring", "(II)Ljava/lang/String;", false),
                mk_method("concat", "(Ljava/lang/String;)Ljava/lang/String;", false),
                mk_method("equals", "(Ljava/lang/Object;)Z", false),
                mk_method("compareTo", "(Ljava/lang/String;)I", false),
                mk_method("indexOf", "(I)I", false),
                mk_method("indexOf", "(Ljava/lang/String;)I", false),
                mk_method("toUpperCase", "()Ljava/lang/String;", false),
                mk_method("toLowerCase", "()Ljava/lang/String;", false),
                mk_method("trim", "()Ljava/lang/String;", false),
                mk_method("valueOf", "(I)Ljava/lang/String;", true),
                mk_method("valueOf", "(J)Ljava/lang/String;", true),
                mk_method("valueOf", "(F)Ljava/lang/String;", true),
                mk_method("valueOf", "(D)Ljava/lang/String;", true),
                mk_method("valueOf", "(Z)Ljava/lang/String;", true),
                mk_method("valueOf", "(C)Ljava/lang/String;", true),
                mk_method("valueOf", "(Ljava/lang/Object;)Ljava/lang/String;", true),
            ],
        },
    );

    m.insert(
        "java/lang/StringBuilder".to_string(),
        ClassInfo {
            internal_name: "java/lang/StringBuilder".into(),
            super_name: Some("java/lang/Object".into()),
            interfaces: vec!["java/lang/CharSequence".into()],
            fields: vec![],
            methods: vec![
                mk_method("<init>", "()V", false),
                mk_method("<init>", "(I)V", false),
                mk_method("<init>", "(Ljava/lang/String;)V", false),
                mk_method("append", "(Ljava/lang/String;)Ljava/lang/StringBuilder;", false),
                mk_method("append", "(Ljava/lang/Object;)Ljava/lang/StringBuilder;", false),
                mk_method("append", "(I)Ljava/lang/StringBuilder;", false),
                mk_method("append", "(J)Ljava/lang/StringBuilder;", false),
                mk_method("append", "(F)Ljava/lang/StringBuilder;", false),
                mk_method("append", "(D)Ljava/lang/StringBuilder;", false),
                mk_method("append", "(Z)Ljava/lang/StringBuilder;", false),
                mk_method("append", "(C)Ljava/lang/StringBuilder;", false),
                mk_method("length", "()I", false),
                mk_method("toString", "()Ljava/lang/String;", false),
            ],
        },
    );

    m.insert(
        "java/lang/Math".to_string(),
        ClassInfo {
            internal_name: "java/lang/Math".into(),
            super_name: Some("java/lang/Object".into()),
            interfaces: vec![],
            fields: vec![
                mk_field("PI", "D", true),
                mk_field("E", "D", true),
            ],
            methods: vec![
                mk_method("abs", "(I)I", true),
                mk_method("abs", "(J)J", true),
                mk_method("abs", "(F)F", true),
                mk_method("abs", "(D)D", true),
                mk_method("max", "(II)I", true),
                mk_method("max", "(JJ)J", true),
                mk_method("max", "(DD)D", true),
                mk_method("min", "(II)I", true),
                mk_method("min", "(JJ)J", true),
                mk_method("min", "(DD)D", true),
                mk_method("sqrt", "(D)D", true),
                mk_method("pow", "(DD)D", true),
                mk_method("sin", "(D)D", true),
                mk_method("cos", "(D)D", true),
                mk_method("floor", "(D)D", true),
                mk_method("ceil", "(D)D", true),
            ],
        },
    );

    m.insert(
        "java/lang/Integer".to_string(),
        ClassInfo {
            internal_name: "java/lang/Integer".into(),
            super_name: Some("java/lang/Object".into()),
            interfaces: vec![],
            fields: vec![
                mk_field("MAX_VALUE", "I", true),
                mk_field("MIN_VALUE", "I", true),
            ],
            methods: vec![
                mk_method("parseInt", "(Ljava/lang/String;)I", true),
                mk_method("toString", "(I)Ljava/lang/String;", true),
                mk_method("valueOf", "(I)Ljava/lang/Integer;", true),
                mk_method("intValue", "()I", false),
            ],
        },
    );

    m.insert(
        "java/lang/Long".to_string(),
        ClassInfo {
            internal_name: "java/lang/Long".into(),
            super_name: Some("java/lang/Object".into()),
            interfaces: vec![],
            fields: vec![
                mk_field("MAX_VALUE", "J", true),
                mk_field("MIN_VALUE", "J", true),
            ],
            methods: vec![
                mk_method("parseLong", "(Ljava/lang/String;)J", true),
                mk_method("toString", "(J)Ljava/lang/String;", true),
                mk_method("valueOf", "(J)Ljava/lang/Long;", true),
                mk_method("longValue", "()J", false),
            ],
        },
    );

    m.insert(
        "java/lang/Double".to_string(),
        ClassInfo {
            internal_name: "java/lang/Double".into(),
            super_name: Some("java/lang/Object".into()),
            interfaces: vec![],
            fields: vec![],
            methods: vec![
                mk_method("parseDouble", "(Ljava/lang/String;)D", true),
                mk_method("toString", "(D)Ljava/lang/String;", true),
                mk_method("valueOf", "(D)Ljava/lang/Double;", true),
                mk_method("doubleValue", "()D", false),
            ],
        },
    );

    // Throwable / Exception hierarchy
    m.insert(
        "java/lang/Throwable".to_string(),
        ClassInfo {
            internal_name: "java/lang/Throwable".into(),
            super_name: Some("java/lang/Object".into()),
            interfaces: vec![],
            fields: vec![],
            methods: vec![
                mk_method("<init>", "()V", false),
                mk_method("<init>", "(Ljava/lang/String;)V", false),
                mk_method("getMessage", "()Ljava/lang/String;", false),
                mk_method("toString", "()Ljava/lang/String;", false),
                mk_method("printStackTrace", "()V", false),
            ],
        },
    );
    for (ex, sup) in [
        ("java/lang/Exception", "java/lang/Throwable"),
        ("java/lang/RuntimeException", "java/lang/Exception"),
        ("java/lang/ArithmeticException", "java/lang/RuntimeException"),
        ("java/lang/NullPointerException", "java/lang/RuntimeException"),
        ("java/lang/IllegalArgumentException", "java/lang/RuntimeException"),
        ("java/lang/IllegalStateException", "java/lang/RuntimeException"),
        ("java/lang/IndexOutOfBoundsException", "java/lang/RuntimeException"),
        ("java/lang/ArrayIndexOutOfBoundsException", "java/lang/IndexOutOfBoundsException"),
        ("java/lang/ClassCastException", "java/lang/RuntimeException"),
    ] {
        m.insert(
            ex.to_string(),
            ClassInfo {
                internal_name: ex.into(),
                super_name: Some(sup.into()),
                interfaces: vec![],
                fields: vec![],
                methods: vec![
                    mk_method("<init>", "()V", false),
                    mk_method("<init>", "(Ljava/lang/String;)V", false),
                ],
            },
        );
    }

    // Common interfaces
    m.insert(
        "java/lang/CharSequence".to_string(),
        ClassInfo {
            internal_name: "java/lang/CharSequence".into(),
            super_name: Some("java/lang/Object".into()),
            interfaces: vec![],
            fields: vec![],
            methods: vec![
                mk_method("length", "()I", false),
                mk_method("charAt", "(I)C", false),
                mk_method("toString", "()Ljava/lang/String;", false),
            ],
        },
    );

    m.insert(
        "java/lang/Runnable".to_string(),
        ClassInfo {
            internal_name: "java/lang/Runnable".into(),
            super_name: Some("java/lang/Object".into()),
            interfaces: vec![],
            fields: vec![],
            methods: vec![mk_method("run", "()V", false)],
        },
    );

    m.insert(
        "java/util/List".to_string(),
        ClassInfo {
            internal_name: "java/util/List".into(),
            super_name: Some("java/lang/Object".into()),
            interfaces: vec![],
            fields: vec![],
            methods: vec![
                mk_method("size", "()I", false),
                mk_method("isEmpty", "()Z", false),
                mk_method("add", "(Ljava/lang/Object;)Z", false),
                mk_method("get", "(I)Ljava/lang/Object;", false),
                mk_method("set", "(ILjava/lang/Object;)Ljava/lang/Object;", false),
                mk_method("clear", "()V", false),
            ],
        },
    );

    m.insert(
        "java/util/ArrayList".to_string(),
        ClassInfo {
            internal_name: "java/util/ArrayList".into(),
            super_name: Some("java/lang/Object".into()),
            interfaces: vec!["java/util/List".into()],
            fields: vec![],
            methods: vec![
                mk_method("<init>", "()V", false),
                mk_method("<init>", "(I)V", false),
                mk_method("size", "()I", false),
                mk_method("isEmpty", "()Z", false),
                mk_method("add", "(Ljava/lang/Object;)Z", false),
                mk_method("get", "(I)Ljava/lang/Object;", false),
                mk_method("set", "(ILjava/lang/Object;)Ljava/lang/Object;", false),
                mk_method("clear", "()V", false),
            ],
        },
    );

    m
}
