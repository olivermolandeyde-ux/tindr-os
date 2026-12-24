// SPDX-License-Identifier: Apache-2.0
//! The ACPI namespace: a tree of named objects loaded from Definition Blocks (DSDT and
//! SSDT AML), with lookup and path helpers (ACPI 6.5, 5.3 and 20.4).

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;
use core::fmt;

use crate::Error;
use crate::codec::{Cursor, is_lead_name_char, is_name_char};
use crate::eval;
use crate::value::Value;

/// Deepest nesting of Scope/Device packages accepted while loading.
pub const MAX_LOAD_DEPTH: u8 = 32;

/// One four-character ACPI name segment, stored without trimming.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NameSeg([u8; 4]);

impl NameSeg {
    pub const fn new(bytes: [u8; 4]) -> Self {
        Self(bytes)
    }

    /// Parses `PCI0`, `_SB` or `I` (padded with trailing underscores).
    pub fn parse(s: &str) -> Option<Self> {
        let b = s.as_bytes();
        if b.is_empty() || b.len() > 4 || !is_lead_name_char(b[0]) {
            return None;
        }
        let mut out = *b"____";
        for (i, &c) in b.iter().enumerate() {
            if !is_name_char(c) {
                return None;
            }
            out[i] = c;
        }
        Some(Self(out))
    }

    pub fn as_bytes(&self) -> &[u8; 4] {
        &self.0
    }

    fn trimmed(&self) -> &[u8] {
        let mut n = 4;
        while n > 0 && self.0[n - 1] == b'_' {
            n -= 1;
        }
        &self.0[..n]
    }
}

impl fmt::Display for NameSeg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for &b in self.trimmed() {
            write!(f, "{}", b as char)?;
        }
        Ok(())
    }
}

impl fmt::Debug for NameSeg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self}")
    }
}

/// An absolute namespace path from the root, for example `\_SB.PCI0._CRS`.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Path(Vec<NameSeg>);

impl Path {
    pub const fn root() -> Self {
        Self(Vec::new())
    }

    /// Parses `\_SB.PCI0._CRS` or `PCI0._HID`; the leading `\` is optional.
    pub fn parse(s: &str) -> Option<Self> {
        if s == "\\" {
            return Some(Self::root());
        }
        let rest = s.strip_prefix('\\').unwrap_or(s);
        if rest.is_empty() {
            return None;
        }
        let mut segs = Vec::new();
        for part in rest.split('.') {
            segs.push(NameSeg::parse(part)?);
        }
        Some(Self(segs))
    }

    pub fn from_segs(segs: Vec<NameSeg>) -> Self {
        Self(segs)
    }

    pub fn segs(&self) -> &[NameSeg] {
        &self.0
    }

    pub fn is_root(&self) -> bool {
        self.0.is_empty()
    }

    pub fn push(&mut self, seg: NameSeg) {
        self.0.push(seg);
    }

    /// A new path with `seg` appended.
    pub fn child(&self, seg: NameSeg) -> Self {
        let mut p = self.clone();
        p.0.push(seg);
        p
    }

    pub fn parent(&self) -> Option<Self> {
        let mut p = self.0.clone();
        p.pop()?;
        Some(Self(p))
    }
}

impl fmt::Display for Path {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("\\")?;
        for (i, seg) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str(".")?;
            }
            write!(f, "{seg}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for Path {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "\"{self}\"")
    }
}

/// A NameString as it appears in AML: root or parent prefixes plus path segments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedName {
    pub root: bool,
    pub parents: u8,
    pub segs: Vec<NameSeg>,
}

impl ParsedName {
    pub fn absolute(segs: Vec<NameSeg>) -> Self {
        Self {
            root: true,
            parents: 0,
            segs,
        }
    }

    /// Absolute path relative to `scope` for a declaration (root/`^` prefixes plus
    /// segments, no upward search).
    pub fn resolve_decl(&self, scope: &Path) -> Result<Path, Error> {
        if self.root {
            return Ok(Path(self.segs.clone()));
        }
        let mut segs = scope.segs().to_vec();
        for _ in 0..self.parents {
            segs.pop().ok_or(Error::BadName)?;
        }
        segs.extend_from_slice(&self.segs);
        Ok(Path(segs))
    }
}

/// An Operation Region object (`OperationRegion (name, space, offset, length)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationRegion {
    /// Address space id (0 = SystemMemory, 1 = SystemIO, 2 = PCI_Config, ...).
    pub space: u8,
    pub offset: u64,
    pub length: u64,
}

/// Where the bits of a named field unit live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldLocation {
    /// A plain `Field` in an Operation Region.
    Region {
        region: Path,
        bit_offset: u64,
        bits: u32,
    },
    /// An `IndexField` (index/data register pair). Lookup only.
    Index {
        index: Path,
        data: Path,
        bit_offset: u64,
        bits: u32,
    },
    /// A `BankField`. Lookup only.
    Bank {
        region: Path,
        bank: Path,
        bit_offset: u64,
        bits: u32,
    },
}

/// A control method: its signature and its AML body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Method {
    pub arg_count: u8,
    pub serialized: bool,
    pub sync_level: u8,
    body: Vec<u8>,
}

impl Method {
    /// The AML term list executed when the method is called.
    pub fn body(&self) -> &[u8] {
        &self.body
    }
}

/// A named namespace object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Object {
    Scope,
    Device,
    Processor {
        id: u8,
    },
    PowerResource {
        level: u8,
        order: u16,
    },
    ThermalZone,
    Method(Method),
    Name(Value),
    Alias(Path),
    OperationRegion(OperationRegion),
    Field(FieldLocation),
    Mutex {
        sync_level: u8,
    },
    Event,
    /// A name for some bits of a named buffer, declared outside any method.
    BufferField {
        buffer: Path,
        bit_offset: usize,
        bits: usize,
    },
}

impl Object {
    /// The ACPI object type code (ACPI 6.5, 19.6.96, `ObjectType`).
    pub fn type_code(&self) -> u8 {
        match self {
            Object::Scope => 0,
            Object::Device => 6,
            Object::Processor { .. } => 12,
            Object::PowerResource { .. } => 11,
            Object::ThermalZone => 13,
            Object::Method(_) => 8,
            Object::Name(v) => v.type_code(),
            Object::Alias(_) => 0,
            Object::OperationRegion(_) => 10,
            Object::Field(_) => 5,
            Object::Mutex { .. } => 9,
            Object::Event => 7,
            Object::BufferField { .. } => 14,
        }
    }

    /// True for objects that contain other namespace objects.
    pub fn is_container(&self) -> bool {
        matches!(
            self,
            Object::Scope
                | Object::Device
                | Object::Processor { .. }
                | Object::PowerResource { .. }
                | Object::ThermalZone
        )
    }
}

/// One namespace node: the object and the names of its direct children.
#[derive(Debug, Clone)]
pub struct Node {
    pub object: Object,
    children: BTreeSet<NameSeg>,
}

impl Node {
    /// Names of the direct children, in order.
    pub fn children(&self) -> impl Iterator<Item = &NameSeg> {
        self.children.iter()
    }
}

/// The ACPI namespace loaded from one or more Definition Blocks.
#[derive(Debug)]
pub struct Namespace {
    nodes: BTreeMap<Path, Node>,
}

impl Default for Namespace {
    fn default() -> Self {
        Self::new()
    }
}

enum FieldKind {
    Region { region: Path },
    Index { index: Path, data: Path },
    Bank { region: Path, bank: Path },
}

impl Namespace {
    pub fn new() -> Self {
        let mut nodes = BTreeMap::new();
        nodes.insert(
            Path::root(),
            Node {
                object: Object::Scope,
                children: BTreeSet::new(),
            },
        );
        Self { nodes }
    }

    /// Loads one Definition Block's AML (the bytes after the 36-byte SDT header).
    ///
    /// Objects declared before a malformed term stay in the namespace; the error says what
    /// stopped the scan.
    pub fn load(&mut self, aml: &[u8]) -> Result<(), Error> {
        self.load_with(aml, &eval::NoIo)
    }

    /// The same for a real machine, whose tables read its memory and ports while they
    /// load (code outside any method). What that code writes is not written.
    pub fn load_with(&mut self, aml: &[u8], io: &dyn eval::RegionIo) -> Result<(), Error> {
        let root = Path::root();
        let io = eval::Reading(io);
        self.load_termlist(aml, &root, 0, &io)
    }

    /// The object at `path`, if present.
    pub fn lookup(&self, path: &Path) -> Option<&Object> {
        self.nodes.get(path).map(|n| &n.object)
    }

    pub fn node(&self, path: &Path) -> Option<&Node> {
        self.nodes.get(path)
    }

    /// Every node in path order (the root comes first).
    pub fn iter(&self) -> impl Iterator<Item = (&Path, &Object)> {
        self.nodes.iter().map(|(p, n)| (p, &n.object))
    }

    /// Number of nodes, including the root and implicit scopes.
    pub fn object_count(&self) -> usize {
        self.nodes.len()
    }

    /// Paths of every `Device` object, in path order.
    pub fn devices(&self) -> Vec<Path> {
        self.nodes
            .iter()
            .filter(|(_, n)| matches!(n.object, Object::Device))
            .map(|(p, _)| p.clone())
            .collect()
    }

    /// Direct children of `path`, in order.
    pub fn children(&self, path: &Path) -> Vec<Path> {
        self.nodes
            .get(path)
            .map(|n| n.children.iter().map(|s| path.child(*s)).collect())
            .unwrap_or_default()
    }

    /// Finds the object a NameString refers to from `scope`: root and `^` names resolve
    /// directly; a single segment searches `scope` and every ancestor up to the root.
    /// Resolves a NameString written in `scope` to an existing object.
    pub fn resolve(&self, scope: &Path, name: &ParsedName) -> Option<Path> {
        self.find_path(scope, name)
    }

    pub(crate) fn find_path(&self, scope: &Path, name: &ParsedName) -> Option<Path> {
        if name.root || name.parents > 0 || name.segs.len() != 1 {
            let p = name.resolve_decl(scope).ok()?;
            return self.nodes.contains_key(&p).then_some(p);
        }
        let seg = name.segs[0];
        let mut cur = scope.clone();
        loop {
            let p = cur.child(seg);
            if self.nodes.contains_key(&p) {
                return Some(p);
            }
            cur = cur.parent()?;
        }
    }

    /// Creates `path` and its ancestors as implicit scopes when missing.
    fn ensure_node(&mut self, path: &Path) {
        let mut cur = Path::root();
        for seg in path.segs() {
            let child = cur.child(*seg);
            if !self.nodes.contains_key(&child) {
                self.nodes.insert(
                    child.clone(),
                    Node {
                        object: Object::Scope,
                        children: BTreeSet::new(),
                    },
                );
                if let Some(parent) = self.nodes.get_mut(&cur) {
                    parent.children.insert(*seg);
                }
            }
            cur = child;
        }
    }

    /// Inserts or replaces the object at `path`, keeping existing children.
    fn insert(&mut self, path: &Path, object: Object) -> Result<(), Error> {
        if path.is_root() {
            return Err(Error::BadName);
        }
        self.ensure_node(path);
        if let Some(node) = self.nodes.get_mut(path) {
            node.object = object;
        }
        Ok(())
    }

    /// Opens a container (Scope, Device, Processor, PowerResource, ThermalZone) at `path`,
    /// creating implicit scopes on the way and preserving an existing container's children.
    fn declare_container(&mut self, path: &Path, object: Object) {
        if path.is_root() {
            return;
        }
        self.ensure_node(path);
        if let Some(node) = self.nodes.get_mut(path)
            && node.object.is_container()
        {
            // A later `Scope` on an existing Device, Processor and so on keeps the more
            // specific kind; re-declaring a Device replaces a plain Scope placeholder.
            if !matches!(object, Object::Scope) || matches!(node.object, Object::Scope) {
                node.object = object;
            }
        }
    }

    fn load_termlist(
        &mut self,
        code: &[u8],
        scope: &Path,
        depth: u8,
        io: &eval::Reading<'_>,
    ) -> Result<(), Error> {
        if depth > MAX_LOAD_DEPTH {
            return Err(Error::TooDeep);
        }
        let mut cur = Cursor::new(code);
        while !cur.is_empty() {
            let before = cur.pos();
            self.load_term(&mut cur, scope, depth, io)?;
            if cur.pos() <= before {
                return Err(Error::BadOpcode(cur.peek().unwrap_or(0)));
            }
        }
        Ok(())
    }

    fn load_term(
        &mut self,
        cur: &mut Cursor<'_>,
        scope: &Path,
        depth: u8,
        io: &eval::Reading<'_>,
    ) -> Result<(), Error> {
        let op = cur.peek().ok_or(Error::Truncated)?;
        match op {
            0x06 => {
                // Alias (SourceName, AliasName)
                cur.next_u8()?;
                let source = cur.name_string()?;
                let alias = cur.name_string()?;
                let source_path = self
                    .find_path(scope, &source)
                    .unwrap_or(source.resolve_decl(scope)?);
                let alias_path = alias.resolve_decl(scope)?;
                self.insert(&alias_path, Object::Alias(source_path))?;
            }
            0x8A..=0x8D | 0x8F => {
                // CreateXField (SourceBuffer, Index, Name): kept, so that methods find
                // the name later. Only a buffer that has a name can be kept.
                cur.next_u8()?;
                let bits = match op {
                    0x8A => 32,
                    0x8B => 16,
                    0x8C => 8,
                    0x8D => 1,
                    _ => 64,
                };
                let named = cur.peek().is_some_and(crate::codec::starts_name);
                if !named {
                    let left = cur.rest().len();
                    cur.bytes(left)?;
                    return Ok(());
                }
                let source = cur.name_string()?;
                let index = eval::eval_constant(self, cur, scope, io)
                    .ok()
                    .and_then(|v| v.as_integer())
                    .and_then(|v| usize::try_from(v).ok());
                let Some(index) = index else {
                    let left = cur.rest().len();
                    cur.bytes(left)?;
                    return Ok(());
                };
                let name = cur.name_string()?;
                let path = name.resolve_decl(scope)?;
                let bit_offset = if op == 0x8D {
                    Some(index)
                } else {
                    index.checked_mul(8)
                };
                if let (Some(buffer), Some(bit_offset)) =
                    (self.find_path(scope, &source), bit_offset)
                {
                    let field = Object::BufferField {
                        buffer,
                        bit_offset,
                        bits,
                    };
                    // A name declared twice keeps its first meaning.
                    let _ = self.insert(&path, field);
                }
            }
            0x08 => {
                // Name (NameString, DataRefObject)
                cur.next_u8()?;
                let name = cur.name_string()?;
                let value = eval::eval_constant(self, cur, scope, io)?;
                let path = name.resolve_decl(scope)?;
                self.insert(&path, Object::Name(value))?;
            }
            0x10 => {
                // Scope (NameString) { TermList }
                cur.next_u8()?;
                let mut pkg = cur.package()?;
                let name = pkg.name_string()?;
                let path = name.resolve_decl(scope)?;
                if path.is_root() {
                    self.load_termlist(pkg.rest(), &path, depth + 1, io)?;
                } else {
                    self.declare_container(&path, Object::Scope);
                    self.load_termlist(pkg.rest(), &path, depth + 1, io)?;
                }
            }
            0x14 => {
                // Method (NameString, MethodFlags) { TermList }
                cur.next_u8()?;
                let mut pkg = cur.package()?;
                let name = pkg.name_string()?;
                let flags = pkg.next_u8()?;
                let path = name.resolve_decl(scope)?;
                let method = Method {
                    arg_count: flags & 0x07,
                    serialized: flags & 0x08 != 0,
                    sync_level: flags >> 4,
                    body: pkg.rest().to_vec(),
                };
                self.insert(&path, Object::Method(method))?;
            }
            0x15 => {
                // External (NameString, ObjectType, ArgumentCount)
                cur.next_u8()?;
                let _ = cur.name_string()?;
                cur.next_u8()?;
                cur.next_u8()?;
            }
            0x5B => {
                cur.next_u8()?;
                self.load_ext_term(cur, scope, depth, io)?;
            }
            0xA0 => {
                // Module-level If (Predicate) { TermList } [Else { TermList }]
                cur.next_u8()?;
                let mut pkg = cur.package()?;
                let taken = eval::eval_constant(self, &mut pkg, scope, io)
                    .ok()
                    .and_then(|v| v.as_integer())
                    .is_some_and(|v| v != 0);
                let body = pkg.rest();
                let else_body = if cur.peek() == Some(0xA1) {
                    cur.next_u8()?;
                    let epkg = cur.package()?;
                    Some(epkg.rest())
                } else {
                    None
                };
                let chosen = if taken { Some(body) } else { else_body };
                if let Some(code) = chosen {
                    self.load_termlist(code, scope, depth + 1, io)?;
                }
            }
            0xA1 => {
                // Stray Else: skip its package.
                cur.next_u8()?;
                let _ = cur.package()?;
            }
            0xA3 => {
                cur.next_u8()?;
            }
            _ => {
                // Module-level expression or named Create*Field: evaluate and discard.
                // A term that fails names something that is not there (yet): how long it
                // is cannot be told, so the rest of this list is passed over, and what
                // encloses it goes on.
                if eval::eval_constant(self, cur, scope, io).is_err() {
                    let left = cur.rest().len();
                    cur.bytes(left)?;
                }
            }
        }
        Ok(())
    }

    fn load_ext_term(
        &mut self,
        cur: &mut Cursor<'_>,
        scope: &Path,
        depth: u8,
        io: &eval::Reading<'_>,
    ) -> Result<(), Error> {
        let ext = cur.next_u8()?;
        match ext {
            0x01 => {
                // Mutex (NameString, SyncFlags)
                let name = cur.name_string()?;
                let sync_level = cur.next_u8()? & 0x0f;
                let path = name.resolve_decl(scope)?;
                self.insert(&path, Object::Mutex { sync_level })?;
            }
            0x02 => {
                // Event (NameString)
                let name = cur.name_string()?;
                let path = name.resolve_decl(scope)?;
                self.insert(&path, Object::Event)?;
            }
            0x80 => {
                // OperationRegion (NameString, RegionSpace, RegionOffset, RegionLen)
                let name = cur.name_string()?;
                let space = cur.next_u8()?;
                let offset = eval::eval_constant(self, cur, scope, io)?
                    .as_integer()
                    .unwrap_or(0);
                let length = eval::eval_constant(self, cur, scope, io)?
                    .as_integer()
                    .unwrap_or(0);
                let path = name.resolve_decl(scope)?;
                self.insert(
                    &path,
                    Object::OperationRegion(OperationRegion {
                        space,
                        offset,
                        length,
                    }),
                )?;
            }
            0x81 => {
                // Field (RegionName, FieldFlags, FieldList)
                let mut pkg = cur.package()?;
                let region_name = pkg.name_string()?;
                let _flags = pkg.next_u8()?;
                let region = self
                    .find_path(scope, &region_name)
                    .unwrap_or(region_name.resolve_decl(scope)?);
                self.parse_field_list(pkg.rest(), scope, &FieldKind::Region { region })?;
            }
            0x82 => {
                // Device (NameString) { TermList }
                let mut pkg = cur.package()?;
                let name = pkg.name_string()?;
                let path = name.resolve_decl(scope)?;
                self.declare_container(&path, Object::Device);
                self.load_termlist(pkg.rest(), &path, depth + 1, io)?;
            }
            0x83 => {
                // Processor (NameString, ProcID, PblkAddr, PblkLen) { TermList }
                let mut pkg = cur.package()?;
                let name = pkg.name_string()?;
                let id = pkg.next_u8()?;
                let _pblk = pkg.u32()?;
                let _pblk_len = pkg.next_u8()?;
                let path = name.resolve_decl(scope)?;
                self.declare_container(&path, Object::Processor { id });
                self.load_termlist(pkg.rest(), &path, depth + 1, io)?;
            }
            0x84 => {
                // PowerResource (NameString, SystemLevel, ResourceOrder) { TermList }
                let mut pkg = cur.package()?;
                let name = pkg.name_string()?;
                let level = pkg.next_u8()?;
                let order = pkg.u16()?;
                let path = name.resolve_decl(scope)?;
                self.declare_container(&path, Object::PowerResource { level, order });
                self.load_termlist(pkg.rest(), &path, depth + 1, io)?;
            }
            0x85 => {
                // ThermalZone (NameString) { TermList }
                let mut pkg = cur.package()?;
                let name = pkg.name_string()?;
                let path = name.resolve_decl(scope)?;
                self.declare_container(&path, Object::ThermalZone);
                self.load_termlist(pkg.rest(), &path, depth + 1, io)?;
            }
            0x86 => {
                // IndexField (IndexName, DataName, FieldFlags, FieldList)
                let mut pkg = cur.package()?;
                let index_name = pkg.name_string()?;
                let data_name = pkg.name_string()?;
                let _flags = pkg.next_u8()?;
                let index = self
                    .find_path(scope, &index_name)
                    .unwrap_or(index_name.resolve_decl(scope)?);
                let data = self
                    .find_path(scope, &data_name)
                    .unwrap_or(data_name.resolve_decl(scope)?);
                self.parse_field_list(pkg.rest(), scope, &FieldKind::Index { index, data })?;
            }
            0x87 => {
                // BankField (RegionName, BankName, BankValue, FieldFlags, FieldList)
                let mut pkg = cur.package()?;
                let region_name = pkg.name_string()?;
                let bank_name = pkg.name_string()?;
                let _bank_value = eval::eval_constant(self, &mut pkg, scope, io)?
                    .as_integer()
                    .unwrap_or(0);
                let _flags = pkg.next_u8()?;
                let region = self
                    .find_path(scope, &region_name)
                    .unwrap_or(region_name.resolve_decl(scope)?);
                let bank = self
                    .find_path(scope, &bank_name)
                    .unwrap_or(bank_name.resolve_decl(scope)?);
                self.parse_field_list(pkg.rest(), scope, &FieldKind::Bank { region, bank })?;
            }
            0x88 => {
                // DataRegion (NameString, TermArg, TermArg, TermArg)
                let name = cur.name_string()?;
                for _ in 0..3 {
                    let _ = eval::eval_constant(self, cur, scope, io)?;
                }
                let path = name.resolve_decl(scope)?;
                self.insert(&path, Object::Name(Value::Uninitialized))?;
            }
            _ => return Err(Error::Unsupported(0x5B00 | u16::from(ext))),
        }
        Ok(())
    }

    fn parse_field_list(
        &mut self,
        code: &[u8],
        scope: &Path,
        kind: &FieldKind,
    ) -> Result<(), Error> {
        let mut cur = Cursor::new(code);
        let mut bit = 0u64;
        while let Some(b) = cur.peek() {
            match b {
                0x00 => {
                    // ReservedField: 0x00 PkgLength (bits)
                    cur.next_u8()?;
                    let bits = cur.pkglength()? as u64;
                    bit = bit.checked_add(bits).ok_or(Error::OutOfRange)?;
                }
                0x01 => {
                    // AccessField: AccessType, AccessAttrib
                    cur.next_u8()?;
                    cur.next_u8()?;
                    cur.next_u8()?;
                }
                0x02 => {
                    // ConnectField: NameString or BufferOp
                    cur.next_u8()?;
                    if cur.peek() == Some(0x11) {
                        cur.next_u8()?;
                        let _ = cur.package()?;
                    } else {
                        let _ = cur.name_string()?;
                    }
                }
                0x03 => {
                    // ExtendedAccessField: AccessType, ExtendedAccessAttrib, AccessLength
                    cur.next_u8()?;
                    cur.next_u8()?;
                    cur.next_u8()?;
                    cur.next_u8()?;
                }
                b if is_lead_name_char(b) => {
                    let seg = cur.name_seg()?;
                    let bits = cur.pkglength()? as u64;
                    let path = scope.child(seg);
                    let location = match kind {
                        FieldKind::Region { region } => FieldLocation::Region {
                            region: region.clone(),
                            bit_offset: bit,
                            bits: bits.min(u64::from(u32::MAX)) as u32,
                        },
                        FieldKind::Index { index, data } => FieldLocation::Index {
                            index: index.clone(),
                            data: data.clone(),
                            bit_offset: bit,
                            bits: bits.min(u64::from(u32::MAX)) as u32,
                        },
                        FieldKind::Bank { region, bank } => FieldLocation::Bank {
                            region: region.clone(),
                            bank: bank.clone(),
                            bit_offset: bit,
                            bits: bits.min(u64::from(u32::MAX)) as u32,
                        },
                    };
                    self.insert(&path, Object::Field(location))?;
                    bit = bit.checked_add(bits).ok_or(Error::OutOfRange)?;
                }
                other => return Err(Error::BadOpcode(other)),
            }
        }
        Ok(())
    }
}
