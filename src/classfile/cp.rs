use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CpEntry {
    Utf8(String),
    Integer(i32),
    Float(u32),  // f32::to_bits()
    Long(i64),
    Double(u64), // f64::to_bits()
    Class(u16),
    String(u16),
    Fieldref(u16, u16),
    Methodref(u16, u16),
    InterfaceMethodref(u16, u16),
    NameAndType(u16, u16),
}

#[derive(Debug, Default)]
pub struct ConstantPool {
    /// Stored entries paired with their 1-based CP index.
    entries: Vec<(u16, CpEntry)>,
    index_map: HashMap<CpEntry, u16>,
    /// Next available 1-based CP slot (starts at 1; incremented by 2 for Long/Double).
    next_index: u16,
}

impl ConstantPool {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            index_map: HashMap::new(),
            next_index: 1,
        }
    }

    pub fn count(&self) -> u16 {
        self.next_index
    }

    fn intern(&mut self, entry: CpEntry) -> u16 {
        if let Some(&idx) = self.index_map.get(&entry) {
            return idx;
        }
        let idx = self.next_index;
        let width = match entry {
            CpEntry::Long(_) | CpEntry::Double(_) => 2,
            _ => 1,
        };
        self.next_index = self
            .next_index
            .checked_add(width)
            .expect("Constant pool overflow (> 65535 entries)");
        self.index_map.insert(entry.clone(), idx);
        self.entries.push((idx, entry));
        idx
    }

    pub fn utf8(&mut self, s: &str) -> u16 {
        self.intern(CpEntry::Utf8(s.to_string()))
    }

    pub fn integer(&mut self, v: i32) -> u16 {
        self.intern(CpEntry::Integer(v))
    }

    pub fn float(&mut self, v: f32) -> u16 {
        self.intern(CpEntry::Float(v.to_bits()))
    }

    pub fn long(&mut self, v: i64) -> u16 {
        self.intern(CpEntry::Long(v))
    }

    pub fn double(&mut self, v: f64) -> u16 {
        self.intern(CpEntry::Double(v.to_bits()))
    }

    pub fn class(&mut self, internal_name: &str) -> u16 {
        let name_idx = self.utf8(internal_name);
        self.intern(CpEntry::Class(name_idx))
    }

    pub fn string(&mut self, s: &str) -> u16 {
        let utf8_idx = self.utf8(s);
        self.intern(CpEntry::String(utf8_idx))
    }

    pub fn name_and_type(&mut self, name: &str, desc: &str) -> u16 {
        let n = self.utf8(name);
        let d = self.utf8(desc);
        self.intern(CpEntry::NameAndType(n, d))
    }

    pub fn fieldref(&mut self, class: &str, name: &str, desc: &str) -> u16 {
        let c = self.class(class);
        let nt = self.name_and_type(name, desc);
        self.intern(CpEntry::Fieldref(c, nt))
    }

    pub fn methodref(&mut self, class: &str, name: &str, desc: &str) -> u16 {
        let c = self.class(class);
        let nt = self.name_and_type(name, desc);
        self.intern(CpEntry::Methodref(c, nt))
    }

    pub fn interface_methodref(&mut self, class: &str, name: &str, desc: &str) -> u16 {
        let c = self.class(class);
        let nt = self.name_and_type(name, desc);
        self.intern(CpEntry::InterfaceMethodref(c, nt))
    }

    pub fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.next_index.to_be_bytes());
        for (_, entry) in &self.entries {
            match entry {
                CpEntry::Utf8(s) => {
                    let bytes = encode_mutf8(s);
                    out.push(1);
                    out.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
                    out.extend_from_slice(&bytes);
                }
                CpEntry::Integer(v) => {
                    out.push(3);
                    out.extend_from_slice(&v.to_be_bytes());
                }
                CpEntry::Float(bits) => {
                    out.push(4);
                    out.extend_from_slice(&bits.to_be_bytes());
                }
                CpEntry::Long(v) => {
                    out.push(5);
                    out.extend_from_slice(&v.to_be_bytes());
                }
                CpEntry::Double(bits) => {
                    out.push(6);
                    out.extend_from_slice(&bits.to_be_bytes());
                }
                CpEntry::Class(ni) => {
                    out.push(7);
                    out.extend_from_slice(&ni.to_be_bytes());
                }
                CpEntry::String(si) => {
                    out.push(8);
                    out.extend_from_slice(&si.to_be_bytes());
                }
                CpEntry::Fieldref(c, nt) => {
                    out.push(9);
                    out.extend_from_slice(&c.to_be_bytes());
                    out.extend_from_slice(&nt.to_be_bytes());
                }
                CpEntry::Methodref(c, nt) => {
                    out.push(10);
                    out.extend_from_slice(&c.to_be_bytes());
                    out.extend_from_slice(&nt.to_be_bytes());
                }
                CpEntry::InterfaceMethodref(c, nt) => {
                    out.push(11);
                    out.extend_from_slice(&c.to_be_bytes());
                    out.extend_from_slice(&nt.to_be_bytes());
                }
                CpEntry::NameAndType(n, d) => {
                    out.push(12);
                    out.extend_from_slice(&n.to_be_bytes());
                    out.extend_from_slice(&d.to_be_bytes());
                }
            }
        }
    }
}

/// Encode a Rust `&str` into JVM Modified UTF-8 (JVMS §4.4.7).
pub fn encode_mutf8(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for ch in s.chars() {
        let code = ch as u32;
        if code == 0 {
            out.push(0xC0);
            out.push(0x80);
        } else if code <= 0x7F {
            out.push(code as u8);
        } else if code <= 0x7FF {
            out.push((0xC0 | ((code >> 6) & 0x1F)) as u8);
            out.push((0x80 | (code & 0x3F)) as u8);
        } else if code <= 0xFFFF {
            out.push((0xE0 | ((code >> 12) & 0x0F)) as u8);
            out.push((0x80 | ((code >> 6) & 0x3F)) as u8);
            out.push((0x80 | (code & 0x3F)) as u8);
        } else {
            // Supplementary character encoded as UTF-16 surrogate pair in 6 bytes
            let u = code - 0x10000;
            let hi = 0xD800 + ((u >> 10) & 0x3FF);
            let lo = 0xDC00 + (u & 0x3FF);
            for unit in [hi, lo] {
                out.push((0xE0 | ((unit >> 12) & 0x0F)) as u8);
                out.push((0x80 | ((unit >> 6) & 0x3F)) as u8);
                out.push((0x80 | (unit & 0x3F)) as u8);
            }
        }
    }
    out
}
