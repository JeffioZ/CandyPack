//! Type-erased static reflection kernel.
//!
//! This is the ONLY module in `candypack` permitted to use `unsafe`. All format
//! encoders and decoders (`json`, `toml`, `convert`) are `#![forbid(unsafe_code)]`
//! and interact exclusively through [`Peek`] (read-only) and [`Slot`] / [`StructWriter`]
//! (safe write-only) abstractions.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::Hash;
use std::marker::PhantomData;
use std::mem::{self, MaybeUninit};
use std::path::PathBuf;
use std::ptr::{self, NonNull};

use crate::error::{Error, ErrorKind, Result};
use crate::value::Value;

// ============================================================================
// Typed, lifetime-bound erased pointers (zero runtime overhead)
// ============================================================================

/// Erased read-only pointer to an initialized value valid for `'a`.
#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct PtrConst<'a> {
    ptr: NonNull<u8>,
    _marker: PhantomData<&'a ()>,
}

/// Erased mutable pointer to an initialized value valid for `'a`.
#[repr(transparent)]
pub struct PtrMut<'a> {
    ptr: NonNull<u8>,
    _marker: PhantomData<&'a mut ()>,
}

/// Erased mutable pointer to an uninitialized slot valid for `'a`.
#[repr(transparent)]
pub struct PtrUninit<'a> {
    ptr: NonNull<u8>,
    _marker: PhantomData<&'a mut ()>,
}

impl<'a> PtrConst<'a> {
    #[inline]
    pub fn new<T>(r: &'a T) -> Self {
        Self {
            ptr: NonNull::from(r).cast(),
            _marker: PhantomData,
        }
    }

    #[inline]
    pub fn as_ptr(self) -> *const u8 {
        self.ptr.as_ptr()
    }

    /// # Safety
    /// `offset` must stay within the allocation of the struct and point to an initialized field.
    #[inline]
    pub unsafe fn field(self, offset: usize) -> Self {
        Self {
            ptr: unsafe { NonNull::new_unchecked(self.ptr.as_ptr().add(offset)) },
            _marker: PhantomData,
        }
    }

    /// # Safety
    /// Caller must ensure `self` points to a valid initialized `T`.
    #[inline]
    pub unsafe fn as_ref<T>(self) -> &'a T {
        unsafe { &*self.ptr.cast::<T>().as_ptr() }
    }
}

impl<'a> PtrMut<'a> {
    #[inline]
    pub fn new<T>(r: &'a mut T) -> Self {
        Self {
            ptr: NonNull::from(r).cast(),
            _marker: PhantomData,
        }
    }

    #[inline]
    pub(crate) unsafe fn from_raw(ptr: NonNull<u8>) -> Self {
        Self {
            ptr,
            _marker: PhantomData,
        }
    }

    #[inline]
    pub fn as_mut_ptr(&mut self) -> *mut u8 {
        self.ptr.as_ptr()
    }

    #[inline]
    pub fn as_const(&self) -> PtrConst<'_> {
        PtrConst {
            ptr: self.ptr,
            _marker: PhantomData,
        }
    }

    /// # Safety
    /// `offset` must stay within the struct allocation and point to an initialized field.
    #[inline]
    pub unsafe fn field_mut(&mut self, offset: usize) -> PtrMut<'_> {
        PtrMut {
            ptr: unsafe { NonNull::new_unchecked(self.ptr.as_ptr().add(offset)) },
            _marker: PhantomData,
        }
    }

    /// # Safety
    /// Caller must ensure `self` points to a valid initialized `T`.
    #[inline]
    pub unsafe fn as_mut<T>(&mut self) -> &mut T {
        unsafe { &mut *self.ptr.cast::<T>().as_ptr() }
    }
}

impl<'a> PtrUninit<'a> {
    #[inline]
    pub fn new<T>(slot: &'a mut MaybeUninit<T>) -> Self {
        Self {
            ptr: NonNull::from(slot).cast(),
            _marker: PhantomData,
        }
    }

    #[inline]
    pub(crate) unsafe fn from_raw(ptr: NonNull<u8>) -> Self {
        Self {
            ptr,
            _marker: PhantomData,
        }
    }

    #[inline]
    pub fn as_mut_ptr(&mut self) -> *mut u8 {
        self.ptr.as_ptr()
    }

    /// # Safety
    /// `offset` must stay within the struct allocation.
    #[inline]
    pub unsafe fn field_uninit(&mut self, offset: usize) -> PtrUninit<'_> {
        PtrUninit {
            ptr: unsafe { NonNull::new_unchecked(self.ptr.as_ptr().add(offset)) },
            _marker: PhantomData,
        }
    }

    /// Writes `value` into this uninitialized slot and converts it into an initialized [`PtrMut`].
    ///
    /// # Safety
    /// `self` must be properly aligned and sized for `T`.
    #[inline]
    pub unsafe fn write<T>(self, value: T) -> PtrMut<'a> {
        unsafe {
            self.ptr.cast::<T>().as_ptr().write(value);
        }
        PtrMut {
            ptr: self.ptr,
            _marker: PhantomData,
        }
    }
}

// ============================================================================
// Static reflection metadata
// ============================================================================

/// Lazy function pointer to a [`TypeDesc`], preventing const-eval cycles on recursive types.
pub type TypeRef = fn() -> &'static TypeDesc;

/// Core reflection trait implemented for all CandyPack-compatible types.
pub trait Reflect: Sized + 'static {
    const DESC: &'static TypeDesc;
}

/// Marker trait indicating a type supports serialization (`Pack`).
pub trait Pack: Reflect {}

/// Marker trait indicating a type supports deserialization (`Unpack`).
pub trait Unpack: Reflect {}

/// Convenience helper for macro-generated `TypeRef` entries.
#[inline]
pub fn desc_of<T: Reflect>() -> &'static TypeDesc {
    T::DESC
}

/// Opaque type descriptor for `#[pack(with = "...")]` fields whose type does not implement `Reflect`.
#[inline]
pub fn opaque_desc_of<T: 'static>() -> &'static TypeDesc {
    const {
        &TypeDesc {
            name: "<opaque>",
            size: mem::size_of::<T>(),
            align: mem::align_of::<T>(),
            kind: TypeKind::Unit,
            default_in_place: None,
            drop_in_place: drop_erased::<T>,
        }
    }
}

pub struct TypeDesc {
    pub name: &'static str,
    pub size: usize,
    pub align: usize,
    pub kind: TypeKind,
    pub default_in_place: Option<unsafe fn(PtrUninit<'_>)>,
    pub drop_in_place: unsafe fn(PtrMut<'_>),
}

pub enum TypeKind {
    Unit,
    Bool,
    Char,
    I8,
    I16,
    I32,
    I64,
    I128,
    Isize,
    U8,
    U16,
    U32,
    U64,
    U128,
    Usize,
    F32,
    F64,
    String,
    PathBuf,
    CowStr,
    Value,
    Newtype(TypeRef),
    Option(&'static OptionDesc),
    Boxed(&'static BoxDesc),
    List(&'static ListDesc),
    Array(&'static ArrayDesc),
    Tuple(&'static TupleDesc),
    Map(&'static MapDesc),
    Struct(&'static StructDesc),
    Enum(&'static EnumDesc),
}

// Bitflags for `FieldDesc::flags`
pub const FIELD_SKIP_SER: u16 = 1 << 0;
pub const FIELD_SKIP_DE: u16 = 1 << 1;
pub const FIELD_FLATTEN: u16 = 1 << 2;
pub const FIELD_HAS_DEFAULT: u16 = 1 << 3;

// Bitflags for `StructDesc::flags`
pub const STRUCT_HAS_DEFAULT: u16 = 1 << 0;
pub const STRUCT_DENY_UNKNOWN: u16 = 1 << 1;
pub const STRUCT_TUPLE: u16 = 1 << 2;

pub struct FieldDesc {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub offset: usize,
    pub ty: TypeRef,
    pub flags: u16,
    pub default_fn: Option<unsafe fn(PtrUninit<'_>)>,
    pub skip_ser_if: Option<unsafe fn(PtrConst<'_>) -> bool>,
    pub custom_ser: Option<unsafe fn(PtrConst<'_>) -> Result<Value>>,
    pub custom_de: Option<unsafe fn(Value, PtrUninit<'_>) -> Result<()>>,
}

pub struct StructDesc {
    pub fields: &'static [FieldDesc],
    pub flags: u16,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EnumTagging {
    External,
    Internal {
        tag: &'static str,
    },
    Adjacent {
        tag: &'static str,
        content: &'static str,
    },
    Untagged,
}

#[derive(Clone, Copy)]
pub enum VariantKind {
    Unit,
    Newtype(TypeRef),
    Tuple(&'static [TypeRef]),
    Struct(&'static [FieldDesc]),
}

pub struct VariantDesc {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub kind: VariantKind,
    pub skip: bool,
    pub is_other: bool,
}

pub type PackVariantFn = unsafe fn(PtrConst<'_>) -> Result<(usize, Value)>;
pub type UnpackVariantFn = unsafe fn(usize, Value, PtrUninit<'_>) -> Result<()>;
pub type SlotInitFn =
    unsafe fn(PtrUninit<'_>, &mut dyn FnMut(Slot<'_>) -> Result<()>) -> Result<()>;
pub type ForEachElemFn =
    unsafe fn(PtrConst<'_>, &mut dyn FnMut(Peek<'_>) -> Result<()>) -> Result<()>;
pub type PushSlotFn = unsafe fn(PtrMut<'_>, &mut dyn FnMut(Slot<'_>) -> Result<()>) -> Result<()>;
pub type IndexedInitFn =
    unsafe fn(PtrUninit<'_>, &mut dyn FnMut(usize, Slot<'_>) -> Result<()>) -> Result<()>;
pub type ForEachMapFn =
    unsafe fn(PtrConst<'_>, &mut dyn FnMut(&str, Peek<'_>) -> Result<()>) -> Result<()>;
pub type InsertMapFn =
    unsafe fn(PtrMut<'_>, String, &mut dyn FnMut(Slot<'_>) -> Result<()>) -> Result<()>;

/// Layout-independent enum bridge: never assumes Rust compiler discriminant/niche layout.
pub struct EnumDesc {
    pub tagging: EnumTagging,
    pub variants: &'static [VariantDesc],
    /// Serializes the active variant to `(variant_index, payload_as_value)`.
    /// For Unit variants, payload is `Value::Null`.
    pub pack_variant: Option<PackVariantFn>,
    /// Constructs a variant from `(variant_index, payload_value)` into an uninitialized enum slot.
    pub unpack_variant: Option<UnpackVariantFn>,
}

pub struct OptionDesc {
    pub inner: TypeRef,
    pub get: unsafe fn(PtrConst<'_>) -> Option<PtrConst<'_>>,
    pub init_none: unsafe fn(PtrUninit<'_>),
    pub init_some: SlotInitFn,
}

pub struct BoxDesc {
    pub inner: TypeRef,
    pub get: unsafe fn(PtrConst<'_>) -> PtrConst<'_>,
    pub init: SlotInitFn,
}

pub struct ListDesc {
    pub elem: TypeRef,
    pub len: unsafe fn(PtrConst<'_>) -> usize,
    pub for_each: ForEachElemFn,
    pub init_empty: unsafe fn(PtrUninit<'_>),
    pub push_slot: PushSlotFn,
}

pub struct ArrayDesc {
    pub elem: TypeRef,
    pub len: usize,
    pub for_each: ForEachElemFn,
    pub init_from: IndexedInitFn,
}

pub struct TupleDesc {
    pub elems: &'static [TypeRef],
    pub for_each: ForEachElemFn,
    pub init_from: IndexedInitFn,
}

pub struct MapDesc {
    pub val: TypeRef,
    pub len: unsafe fn(PtrConst<'_>) -> usize,
    pub for_each: ForEachMapFn,
    pub init_empty: unsafe fn(PtrUninit<'_>),
    pub insert_slot: InsertMapFn,
}

// ============================================================================
// Safe Read-Only View: Peek<'a>
// ============================================================================

/// 100% safe read-only reflection view over any initialized value.
#[derive(Clone, Copy)]
pub struct Peek<'a> {
    ptr: PtrConst<'a>,
    desc: &'static TypeDesc,
}

impl<'a> Peek<'a> {
    #[inline]
    pub fn new<T: Reflect>(val: &'a T) -> Self {
        Self {
            ptr: PtrConst::new(val),
            desc: T::DESC,
        }
    }

    #[inline]
    pub fn desc(self) -> &'static TypeDesc {
        self.desc
    }

    #[inline]
    pub fn kind(self) -> &'static TypeKind {
        &self.desc.kind
    }

    #[inline]
    pub fn as_bool(self) -> Option<bool> {
        matches!(self.desc.kind, TypeKind::Bool).then(|| unsafe { *self.ptr.as_ref::<bool>() })
    }

    #[inline]
    pub fn as_char(self) -> Option<char> {
        matches!(self.desc.kind, TypeKind::Char).then(|| unsafe { *self.ptr.as_ref::<char>() })
    }

    pub fn as_i64(self) -> Option<i64> {
        unsafe {
            match self.desc.kind {
                TypeKind::I8 => Some(i64::from(*self.ptr.as_ref::<i8>())),
                TypeKind::I16 => Some(i64::from(*self.ptr.as_ref::<i16>())),
                TypeKind::I32 => Some(i64::from(*self.ptr.as_ref::<i32>())),
                TypeKind::I64 => Some(*self.ptr.as_ref::<i64>()),
                TypeKind::Isize => i64::try_from(*self.ptr.as_ref::<isize>()).ok(),
                _ => None,
            }
        }
    }

    pub fn as_u64(self) -> Option<u64> {
        unsafe {
            match self.desc.kind {
                TypeKind::U8 => Some(u64::from(*self.ptr.as_ref::<u8>())),
                TypeKind::U16 => Some(u64::from(*self.ptr.as_ref::<u16>())),
                TypeKind::U32 => Some(u64::from(*self.ptr.as_ref::<u32>())),
                TypeKind::U64 => Some(*self.ptr.as_ref::<u64>()),
                TypeKind::Usize => u64::try_from(*self.ptr.as_ref::<usize>()).ok(),
                _ => None,
            }
        }
    }

    pub fn as_i128(self) -> Option<i128> {
        matches!(self.desc.kind, TypeKind::I128).then(|| unsafe { *self.ptr.as_ref::<i128>() })
    }

    pub fn as_u128(self) -> Option<u128> {
        matches!(self.desc.kind, TypeKind::U128).then(|| unsafe { *self.ptr.as_ref::<u128>() })
    }

    pub fn as_f64(self) -> Option<f64> {
        unsafe {
            match self.desc.kind {
                TypeKind::F32 => Some(f64::from(*self.ptr.as_ref::<f32>())),
                TypeKind::F64 => Some(*self.ptr.as_ref::<f64>()),
                _ => None,
            }
        }
    }

    pub fn as_str(self) -> Option<&'a str> {
        unsafe {
            match self.desc.kind {
                TypeKind::String => Some(self.ptr.as_ref::<String>().as_str()),
                TypeKind::CowStr => Some(self.ptr.as_ref::<Cow<'static, str>>().as_ref()),
                _ => None,
            }
        }
    }

    pub fn as_path_str(self) -> Result<&'a str> {
        if matches!(self.desc.kind, TypeKind::PathBuf) {
            let p = unsafe { self.ptr.as_ref::<PathBuf>() };
            p.to_str()
                .ok_or_else(|| Error::new(ErrorKind::InvalidUtf8, "PathBuf contains non-UTF-8"))
        } else {
            Err(Error::new(ErrorKind::TypeMismatch, "expected PathBuf"))
        }
    }

    pub fn as_value(self) -> Option<&'a Value> {
        matches!(self.desc.kind, TypeKind::Value).then(|| unsafe { self.ptr.as_ref::<Value>() })
    }

    pub fn unwrap_newtype(self) -> Option<Peek<'a>> {
        if let TypeKind::Newtype(inner) = self.desc.kind {
            Some(Peek {
                ptr: self.ptr,
                desc: inner(),
            })
        } else {
            None
        }
    }

    pub fn unwrap_box(self) -> Option<Peek<'a>> {
        if let TypeKind::Boxed(bd) = self.desc.kind {
            let inner_ptr = unsafe { (bd.get)(self.ptr) };
            Some(Peek {
                ptr: inner_ptr,
                desc: (bd.inner)(),
            })
        } else {
            None
        }
    }

    pub fn unwrap_option(self) -> Option<Option<Peek<'a>>> {
        if let TypeKind::Option(od) = self.desc.kind {
            let inner_opt = unsafe { (od.get)(self.ptr) };
            Some(inner_opt.map(|p| Peek {
                ptr: p,
                desc: (od.inner)(),
            }))
        } else {
            None
        }
    }

    pub fn list_len(self) -> usize {
        if let TypeKind::List(ld) = self.desc.kind {
            unsafe { (ld.len)(self.ptr) }
        } else {
            0
        }
    }

    pub fn for_each_list(self, mut f: impl FnMut(Peek<'_>) -> Result<()>) -> Result<()> {
        if let TypeKind::List(ld) = self.desc.kind {
            unsafe { (ld.for_each)(self.ptr, &mut f) }
        } else {
            Err(Error::new(ErrorKind::TypeMismatch, "expected list"))
        }
    }

    pub fn for_each_array(self, mut f: impl FnMut(Peek<'_>) -> Result<()>) -> Result<()> {
        if let TypeKind::Array(ad) = self.desc.kind {
            unsafe { (ad.for_each)(self.ptr, &mut f) }
        } else {
            Err(Error::new(ErrorKind::TypeMismatch, "expected array"))
        }
    }

    pub fn for_each_tuple(self, mut f: impl FnMut(Peek<'_>) -> Result<()>) -> Result<()> {
        if let TypeKind::Tuple(td) = self.desc.kind {
            unsafe { (td.for_each)(self.ptr, &mut f) }
        } else {
            Err(Error::new(ErrorKind::TypeMismatch, "expected tuple"))
        }
    }

    pub fn for_each_map(self, mut f: impl FnMut(&str, Peek<'_>) -> Result<()>) -> Result<()> {
        if let TypeKind::Map(md) = self.desc.kind {
            unsafe { (md.for_each)(self.ptr, &mut f) }
        } else {
            Err(Error::new(ErrorKind::TypeMismatch, "expected map"))
        }
    }

    pub fn map_len(self) -> usize {
        if let TypeKind::Map(md) = self.desc.kind {
            unsafe { (md.len)(self.ptr) }
        } else {
            0
        }
    }

    pub fn field_peek(self, field: &'static FieldDesc) -> Peek<'a> {
        let fptr = unsafe { self.ptr.field(field.offset) };
        Peek {
            ptr: fptr,
            desc: (field.ty)(),
        }
    }

    pub fn field_should_skip(self, field: &'static FieldDesc) -> bool {
        if (field.flags & FIELD_SKIP_SER) != 0 {
            return true;
        }
        if let Some(pred) = field.skip_ser_if {
            let fptr = unsafe { self.ptr.field(field.offset) };
            return unsafe { pred(fptr) };
        }
        false
    }

    pub fn field_custom_ser(self, field: &'static FieldDesc) -> Option<Result<Value>> {
        let ser_fn = field.custom_ser?;
        let fptr = unsafe { self.ptr.field(field.offset) };
        Some(unsafe { ser_fn(fptr) })
    }

    pub fn pack_enum(self) -> Result<(usize, Value)> {
        if let TypeKind::Enum(ed) = self.desc.kind {
            let pack = ed
                .pack_variant
                .ok_or_else(|| Error::new(ErrorKind::UnsupportedValue, "enum is not Pack"))?;
            unsafe { pack(self.ptr) }
        } else {
            Err(Error::new(ErrorKind::TypeMismatch, "expected enum"))
        }
    }
}

// ============================================================================
// Safe Write Target: Slot<'a> + StructWriter<'a>
// ============================================================================

enum SlotInner<'a> {
    Init(PtrMut<'a>),
    Uninit(PtrUninit<'a>),
}

/// 100% safe write target representing either an initialized or uninitialized memory slot.
///
/// Consuming any `write_*` method leaves the underlying memory in a fully initialized
/// state on `Ok(())`, and cleanly dropped / uninitialized on `Err(_)`.
pub struct Slot<'a> {
    inner: SlotInner<'a>,
    desc: &'static TypeDesc,
}

impl<'a> Slot<'a> {
    #[inline]
    pub fn desc(&self) -> &'static TypeDesc {
        self.desc
    }

    #[inline]
    pub fn kind(&self) -> &'static TypeKind {
        &self.desc.kind
    }

    /// Converts this slot into an uninitialized pointer by dropping any previously
    /// initialized value first.
    #[inline]
    fn into_uninit(self) -> PtrUninit<'a> {
        match self.inner {
            SlotInner::Uninit(u) => u,
            SlotInner::Init(m) => {
                let raw = m.ptr;
                unsafe {
                    (self.desc.drop_in_place)(m);
                    PtrUninit::from_raw(raw)
                }
            }
        }
    }

    #[inline]
    unsafe fn write_typed<T>(self, val: T) {
        let u = self.into_uninit();
        unsafe {
            let _ = u.write(val);
        }
    }

    pub fn write_unit(self) -> Result<()> {
        if matches!(self.desc.kind, TypeKind::Unit) {
            unsafe { self.write_typed(()) };
            Ok(())
        } else {
            Err(self.type_err("unit"))
        }
    }

    pub fn write_bool(self, v: bool) -> Result<()> {
        if matches!(self.desc.kind, TypeKind::Bool) {
            unsafe { self.write_typed(v) };
            Ok(())
        } else {
            Err(self.type_err("bool"))
        }
    }

    pub fn write_i64(self, v: i64) -> Result<()> {
        let name = self.desc.name;
        let range_err = || {
            Error::new(
                ErrorKind::OutOfRange,
                format!("numeric value out of range for {name}"),
            )
        };
        unsafe {
            match self.desc.kind {
                TypeKind::I8 => {
                    let x = i8::try_from(v).map_err(|_| range_err())?;
                    self.write_typed(x);
                }
                TypeKind::I16 => {
                    let x = i16::try_from(v).map_err(|_| range_err())?;
                    self.write_typed(x);
                }
                TypeKind::I32 => {
                    let x = i32::try_from(v).map_err(|_| range_err())?;
                    self.write_typed(x);
                }
                TypeKind::I64 => self.write_typed(v),
                TypeKind::I128 => self.write_typed(i128::from(v)),
                TypeKind::Isize => {
                    let x = isize::try_from(v).map_err(|_| range_err())?;
                    self.write_typed(x);
                }
                TypeKind::U8 => {
                    let x = u8::try_from(v).map_err(|_| range_err())?;
                    self.write_typed(x);
                }
                TypeKind::U16 => {
                    let x = u16::try_from(v).map_err(|_| range_err())?;
                    self.write_typed(x);
                }
                TypeKind::U32 => {
                    let x = u32::try_from(v).map_err(|_| range_err())?;
                    self.write_typed(x);
                }
                TypeKind::U64 => {
                    let x = u64::try_from(v).map_err(|_| range_err())?;
                    self.write_typed(x);
                }
                TypeKind::U128 => {
                    let x = u128::try_from(v).map_err(|_| range_err())?;
                    self.write_typed(x);
                }
                TypeKind::Usize => {
                    let x = usize::try_from(v).map_err(|_| range_err())?;
                    self.write_typed(x);
                }
                TypeKind::F32 => self.write_typed(v as f32),
                TypeKind::F64 => self.write_typed(v as f64),
                TypeKind::Value => self.write_typed(Value::Int(v)),
                _ => return Err(self.type_err("integer")),
            }
        }
        Ok(())
    }

    pub fn write_u64(self, v: u64) -> Result<()> {
        let name = self.desc.name;
        let range_err = || {
            Error::new(
                ErrorKind::OutOfRange,
                format!("numeric value out of range for {name}"),
            )
        };
        unsafe {
            match self.desc.kind {
                TypeKind::I8 => {
                    let x = i8::try_from(v).map_err(|_| range_err())?;
                    self.write_typed(x);
                }
                TypeKind::I16 => {
                    let x = i16::try_from(v).map_err(|_| range_err())?;
                    self.write_typed(x);
                }
                TypeKind::I32 => {
                    let x = i32::try_from(v).map_err(|_| range_err())?;
                    self.write_typed(x);
                }
                TypeKind::I64 => {
                    let x = i64::try_from(v).map_err(|_| range_err())?;
                    self.write_typed(x);
                }
                TypeKind::I128 => self.write_typed(i128::from(v)),
                TypeKind::Isize => {
                    let x = isize::try_from(v).map_err(|_| range_err())?;
                    self.write_typed(x);
                }
                TypeKind::U8 => {
                    let x = u8::try_from(v).map_err(|_| range_err())?;
                    self.write_typed(x);
                }
                TypeKind::U16 => {
                    let x = u16::try_from(v).map_err(|_| range_err())?;
                    self.write_typed(x);
                }
                TypeKind::U32 => {
                    let x = u32::try_from(v).map_err(|_| range_err())?;
                    self.write_typed(x);
                }
                TypeKind::U64 => self.write_typed(v),
                TypeKind::U128 => self.write_typed(u128::from(v)),
                TypeKind::Usize => {
                    let x = usize::try_from(v).map_err(|_| range_err())?;
                    self.write_typed(x);
                }
                TypeKind::F32 => self.write_typed(v as f32),
                TypeKind::F64 => self.write_typed(v as f64),
                TypeKind::Value => self.write_typed(Value::Uint(v)),
                _ => return Err(self.type_err("unsigned integer")),
            }
        }
        Ok(())
    }

    pub fn write_i128(self, v: i128) -> Result<()> {
        if let Ok(i) = i64::try_from(v) {
            return self.write_i64(i);
        }
        let name = self.desc.name;
        let range_err = || {
            Error::new(
                ErrorKind::OutOfRange,
                format!("numeric value out of range for {name}"),
            )
        };
        unsafe {
            match self.desc.kind {
                TypeKind::I128 => self.write_typed(v),
                TypeKind::U128 => {
                    let x = u128::try_from(v).map_err(|_| range_err())?;
                    self.write_typed(x);
                }
                TypeKind::F32 => self.write_typed(v as f32),
                TypeKind::F64 => self.write_typed(v as f64),
                TypeKind::Value => self.write_typed(Value::Float(v as f64)),
                TypeKind::I8
                | TypeKind::I16
                | TypeKind::I32
                | TypeKind::I64
                | TypeKind::Isize
                | TypeKind::U8
                | TypeKind::U16
                | TypeKind::U32
                | TypeKind::U64
                | TypeKind::Usize => return Err(range_err()),
                _ => return Err(self.type_err("128-bit integer")),
            }
        }
        Ok(())
    }

    pub fn write_u128(self, v: u128) -> Result<()> {
        if let Ok(u) = u64::try_from(v) {
            return self.write_u64(u);
        }
        let name = self.desc.name;
        let range_err = || {
            Error::new(
                ErrorKind::OutOfRange,
                format!("numeric value out of range for {name}"),
            )
        };
        unsafe {
            match self.desc.kind {
                TypeKind::U128 => self.write_typed(v),
                TypeKind::I128 => {
                    let x = i128::try_from(v).map_err(|_| range_err())?;
                    self.write_typed(x);
                }
                TypeKind::F32 => self.write_typed(v as f32),
                TypeKind::F64 => self.write_typed(v as f64),
                TypeKind::Value => self.write_typed(Value::Float(v as f64)),
                TypeKind::I8
                | TypeKind::I16
                | TypeKind::I32
                | TypeKind::I64
                | TypeKind::Isize
                | TypeKind::U8
                | TypeKind::U16
                | TypeKind::U32
                | TypeKind::U64
                | TypeKind::Usize => return Err(range_err()),
                _ => return Err(self.type_err("128-bit unsigned integer")),
            }
        }
        Ok(())
    }

    pub fn write_f64(self, v: f64) -> Result<()> {
        unsafe {
            match self.desc.kind {
                TypeKind::F32 => self.write_typed(v as f32),
                TypeKind::F64 => self.write_typed(v),
                TypeKind::Value => self.write_typed(Value::Float(v)),
                _ => return Err(self.type_err("float")),
            }
        }
        Ok(())
    }

    pub fn write_str(self, s: String) -> Result<()> {
        unsafe {
            match self.desc.kind {
                TypeKind::String => self.write_typed(s),
                TypeKind::CowStr => self.write_typed(Cow::<str>::Owned(s)),
                TypeKind::PathBuf => self.write_typed(PathBuf::from(s)),
                TypeKind::Char => {
                    let mut chars = s.chars();
                    let ch = chars
                        .next()
                        .filter(|_| chars.next().is_none())
                        .ok_or_else(|| self.type_err("single-character string"))?;
                    self.write_typed(ch);
                }
                TypeKind::Value => self.write_typed(Value::Str(s)),
                _ => return Err(self.type_err("string")),
            }
        }
        Ok(())
    }

    pub fn write_value(self, v: Value) -> Result<()> {
        if matches!(self.desc.kind, TypeKind::Value) {
            unsafe { self.write_typed(v) };
            Ok(())
        } else {
            crate::convert::write_value_to_slot(v, self)
        }
    }

    pub fn write_none(self) -> Result<()> {
        if let TypeKind::Option(od) = self.desc.kind {
            let u = self.into_uninit();
            unsafe { (od.init_none)(u) };
            Ok(())
        } else {
            Err(self.type_err("Option"))
        }
    }

    pub fn write_some(self, mut f: impl FnMut(Slot<'_>) -> Result<()>) -> Result<()> {
        if let TypeKind::Option(od) = self.desc.kind {
            let u = self.into_uninit();
            unsafe { (od.init_some)(u, &mut f) }
        } else {
            Err(self.type_err("Option"))
        }
    }

    pub fn write_box(self, mut f: impl FnMut(Slot<'_>) -> Result<()>) -> Result<()> {
        if let TypeKind::Boxed(bd) = self.desc.kind {
            let u = self.into_uninit();
            unsafe { (bd.init)(u, &mut f) }
        } else {
            Err(self.type_err("Box"))
        }
    }

    pub fn into_newtype(self) -> Result<Slot<'a>> {
        if let TypeKind::Newtype(inner) = self.desc.kind {
            Ok(Slot {
                inner: self.inner,
                desc: inner(),
            })
        } else {
            Err(self.type_err("newtype"))
        }
    }

    pub fn write_list(self, f: impl FnOnce(&mut ListWriter<'_>) -> Result<()>) -> Result<()> {
        let TypeKind::List(ld) = self.desc.kind else {
            return Err(self.type_err("list"));
        };
        let drop_fn = self.desc.drop_in_place;
        let u = self.into_uninit();
        let raw = u.ptr;
        unsafe {
            (ld.init_empty)(u);
            let mut guard = InitDropGuard {
                ptr: raw,
                drop_fn,
                active: true,
            };
            let mut writer = ListWriter {
                ptr: PtrMut::from_raw(raw),
                ld,
            };
            f(&mut writer)?;
            guard.active = false;
        }
        Ok(())
    }

    pub fn write_array(self, mut f: impl FnMut(usize, Slot<'_>) -> Result<()>) -> Result<()> {
        let TypeKind::Array(ad) = self.desc.kind else {
            return Err(self.type_err("array"));
        };
        let u = self.into_uninit();
        unsafe { (ad.init_from)(u, &mut f) }
    }

    pub fn write_tuple(self, mut f: impl FnMut(usize, Slot<'_>) -> Result<()>) -> Result<()> {
        let TypeKind::Tuple(td) = self.desc.kind else {
            return Err(self.type_err("tuple"));
        };
        let u = self.into_uninit();
        unsafe { (td.init_from)(u, &mut f) }
    }

    pub fn write_map(self, f: impl FnOnce(&mut MapWriter<'_>) -> Result<()>) -> Result<()> {
        let TypeKind::Map(md) = self.desc.kind else {
            return Err(self.type_err("map"));
        };
        let drop_fn = self.desc.drop_in_place;
        let u = self.into_uninit();
        let raw = u.ptr;
        unsafe {
            (md.init_empty)(u);
            let mut guard = InitDropGuard {
                ptr: raw,
                drop_fn,
                active: true,
            };
            let mut writer = MapWriter {
                ptr: PtrMut::from_raw(raw),
                md,
            };
            f(&mut writer)?;
            guard.active = false;
        }
        Ok(())
    }

    pub fn write_enum_variant(self, variant_idx: usize, payload: Value) -> Result<()> {
        let TypeKind::Enum(ed) = self.desc.kind else {
            return Err(self.type_err("enum"));
        };
        let unpack = ed
            .unpack_variant
            .ok_or_else(|| Error::new(ErrorKind::UnsupportedValue, "enum is not Unpack"))?;
        let u = self.into_uninit();
        unsafe { unpack(variant_idx, payload, u) }
    }

    /// Tries candidate variants in order for `#[pack(untagged)]` enums.
    ///
    /// Safe because `unpack_variant` writes into the slot only after payload
    /// deserialization succeeds, leaving the slot uninitialized on `Err`.
    pub fn write_enum_untagged(
        self,
        mut next_candidate: impl FnMut(usize) -> Option<Value>,
    ) -> Result<()> {
        let TypeKind::Enum(ed) = self.desc.kind else {
            return Err(self.type_err("enum"));
        };
        let unpack = ed
            .unpack_variant
            .ok_or_else(|| Error::new(ErrorKind::UnsupportedValue, "enum is not Unpack"))?;
        let u = self.into_uninit();
        let raw = u.ptr;
        for idx in 0..ed.variants.len() {
            if let Some(payload) = next_candidate(idx) {
                if unsafe { unpack(idx, payload, PtrUninit::from_raw(raw)) }.is_ok() {
                    return Ok(());
                }
            }
        }
        Err(Error::new(
            ErrorKind::TypeMismatch,
            "data did not match any variant of untagged enum",
        ))
    }

    /// Drives struct deserialization using either the zero-overhead `Default` path or the
    /// `MaybeUninit` + bitmask `DropGuard` path.
    pub fn write_struct(self, f: impl FnOnce(&mut StructWriter<'_>) -> Result<()>) -> Result<()> {
        let TypeKind::Struct(sd) = self.desc.kind else {
            return Err(self.type_err("struct"));
        };
        let use_default =
            (sd.flags & STRUCT_HAS_DEFAULT) != 0 && self.desc.default_in_place.is_some();
        let def_fn = self.desc.default_in_place;
        let u = self.into_uninit();
        let raw = u.ptr;
        let init_mask = if use_default {
            unsafe {
                (def_fn.unwrap_unchecked())(u);
            }
            FieldMask::all_set(sd.fields.len())
        } else {
            FieldMask::new(sd.fields.len())
        };
        let mut writer = StructWriter {
            base: raw,
            sd,
            committed: false,
            init_mask,
            seen_mask: FieldMask::new(sd.fields.len()),
            _marker: PhantomData,
        };
        f(&mut writer)?;
        if use_default {
            writer.apply_explicit_field_defaults();
        } else {
            writer.fill_missing_defaults()?;
        }
        writer.committed = true;
        Ok(())
    }

    fn type_err(&self, expected: &str) -> Error {
        Error::new(
            ErrorKind::TypeMismatch,
            format!("expected {expected}, target is {}", self.desc.name),
        )
    }
}

struct InitDropGuard {
    ptr: NonNull<u8>,
    drop_fn: unsafe fn(PtrMut<'_>),
    active: bool,
}

impl Drop for InitDropGuard {
    fn drop(&mut self) {
        if self.active {
            unsafe {
                (self.drop_fn)(PtrMut::from_raw(self.ptr));
            }
        }
    }
}

/// Compact bitmask tracking which struct fields have been initialized.
enum FieldMask {
    Small(u64),
    Large(Vec<u64>),
}

impl FieldMask {
    fn new(len: usize) -> Self {
        if len <= 64 {
            Self::Small(0)
        } else {
            Self::Large(vec![0; len.div_ceil(64)])
        }
    }

    fn all_set(len: usize) -> Self {
        if len == 0 {
            Self::Small(0)
        } else if len < 64 {
            Self::Small((1u64 << len) - 1)
        } else if len == 64 {
            Self::Small(u64::MAX)
        } else {
            let full = len / 64;
            let rem = len % 64;
            let mut v = vec![u64::MAX; full];
            if rem > 0 {
                v.push((1u64 << rem) - 1);
            }
            Self::Large(v)
        }
    }

    fn is_set(&self, idx: usize) -> bool {
        match self {
            Self::Small(m) => (*m & (1u64 << idx)) != 0,
            Self::Large(v) => (v[idx / 64] & (1u64 << (idx % 64))) != 0,
        }
    }

    fn set(&mut self, idx: usize) {
        match self {
            Self::Small(m) => *m |= 1u64 << idx,
            Self::Large(v) => v[idx / 64] |= 1u64 << (idx % 64),
        }
    }

    fn clear(&mut self, idx: usize) {
        match self {
            Self::Small(m) => *m &= !(1u64 << idx),
            Self::Large(v) => v[idx / 64] &= !(1u64 << (idx % 64)),
        }
    }
}

pub struct ListWriter<'a> {
    ptr: PtrMut<'a>,
    ld: &'static ListDesc,
}

impl ListWriter<'_> {
    pub fn push(&mut self, mut f: impl FnMut(Slot<'_>) -> Result<()>) -> Result<()> {
        unsafe { (self.ld.push_slot)(PtrMut::from_raw(self.ptr.ptr), &mut f) }
    }
}

pub struct MapWriter<'a> {
    ptr: PtrMut<'a>,
    md: &'static MapDesc,
}

impl MapWriter<'_> {
    pub fn insert(&mut self, key: String, mut f: impl FnMut(Slot<'_>) -> Result<()>) -> Result<()> {
        unsafe { (self.md.insert_slot)(PtrMut::from_raw(self.ptr.ptr), key, &mut f) }
    }
}

pub struct StructWriter<'a> {
    base: NonNull<u8>,
    sd: &'static StructDesc,
    committed: bool,
    init_mask: FieldMask,
    seen_mask: FieldMask,
    _marker: PhantomData<&'a mut ()>,
}

impl Drop for StructWriter<'_> {
    fn drop(&mut self) {
        if !self.committed {
            for (idx, field) in self.sd.fields.iter().enumerate() {
                if self.init_mask.is_set(idx) {
                    let desc = (field.ty)();
                    unsafe {
                        let p = NonNull::new_unchecked(self.base.as_ptr().add(field.offset));
                        (desc.drop_in_place)(PtrMut::from_raw(p));
                    }
                }
            }
        }
    }
}

impl StructWriter<'_> {
    pub fn desc(&self) -> &'static StructDesc {
        self.sd
    }

    pub fn find_field(&self, key: &str) -> Option<usize> {
        self.sd.fields.iter().position(|f| {
            (f.flags & FIELD_SKIP_DE) == 0
                && (f.flags & FIELD_FLATTEN) == 0
                && (f.name == key || f.aliases.contains(&key))
        })
    }

    pub fn write_field(
        &mut self,
        idx: usize,
        f: impl FnOnce(Slot<'_>) -> Result<()>,
    ) -> Result<()> {
        let field = &self.sd.fields[idx];
        let desc = (field.ty)();
        let p = unsafe { NonNull::new_unchecked(self.base.as_ptr().add(field.offset)) };
        if let Some(custom_de) = field.custom_de {
            // Custom deserializer receives a `Value`. Parse first so any parse error
            // leaves the previously initialized field intact for Drop.
            let mut val = Value::Null;
            let val_slot = Slot {
                inner: SlotInner::Init(PtrMut::new(&mut val)),
                desc: Value::DESC,
            };
            f(val_slot)?;
            if self.init_mask.is_set(idx) {
                self.init_mask.clear(idx);
                unsafe { (desc.drop_in_place)(PtrMut::from_raw(p)) };
            }
            unsafe { custom_de(val, PtrUninit::from_raw(p))? };
            self.init_mask.set(idx);
            self.seen_mask.set(idx);
            return Ok(());
        }
        // Always drop any previously initialized value and clear `init_mask` before
        // handing an uninitialized slot to `f`, preventing double-drop on failure/unwind.
        if self.init_mask.is_set(idx) {
            self.init_mask.clear(idx);
            unsafe { (desc.drop_in_place)(PtrMut::from_raw(p)) };
        }
        let fresh = Slot {
            inner: SlotInner::Uninit(unsafe { PtrUninit::from_raw(p) }),
            desc,
        };
        f(fresh)?;
        self.init_mask.set(idx);
        self.seen_mask.set(idx);
        Ok(())
    }

    /// Applies explicit `#[pack(default = "fn")]` overrides for fields omitted from input
    /// when the struct was initialized via `Default::default()`.
    fn apply_explicit_field_defaults(&mut self) {
        for (idx, field) in self.sd.fields.iter().enumerate() {
            if self.seen_mask.is_set(idx) {
                continue;
            }
            if let Some(def_fn) = field.default_fn {
                let desc = (field.ty)();
                unsafe {
                    let p = NonNull::new_unchecked(self.base.as_ptr().add(field.offset));
                    if self.init_mask.is_set(idx) {
                        self.init_mask.clear(idx);
                        (desc.drop_in_place)(PtrMut::from_raw(p));
                    }
                    def_fn(PtrUninit::from_raw(p));
                }
                self.init_mask.set(idx);
                self.seen_mask.set(idx);
            }
        }
    }

    fn fill_missing_defaults(&mut self) -> Result<()> {
        for (idx, field) in self.sd.fields.iter().enumerate() {
            if self.init_mask.is_set(idx) {
                continue;
            }
            let desc = (field.ty)();
            let p = unsafe { NonNull::new_unchecked(self.base.as_ptr().add(field.offset)) };
            if let Some(def_fn) = field.default_fn {
                unsafe { def_fn(PtrUninit::from_raw(p)) };
                self.init_mask.set(idx);
                self.seen_mask.set(idx);
            } else if (field.flags & (FIELD_HAS_DEFAULT | FIELD_SKIP_DE)) != 0 {
                if let Some(type_def) = desc.default_in_place {
                    unsafe { type_def(PtrUninit::from_raw(p)) };
                    self.init_mask.set(idx);
                    self.seen_mask.set(idx);
                } else {
                    return Err(Error::new(
                        ErrorKind::MissingField,
                        format!("missing field `{}` (no Default impl)", field.name),
                    ));
                }
            } else if matches!(desc.kind, TypeKind::Option(_)) {
                if let TypeKind::Option(od) = desc.kind {
                    unsafe { (od.init_none)(PtrUninit::from_raw(p)) };
                    self.init_mask.set(idx);
                    self.seen_mask.set(idx);
                }
            } else {
                return Err(Error::new(
                    ErrorKind::MissingField,
                    format!("missing required field `{}`", field.name),
                ));
            }
        }
        Ok(())
    }
}

/// Top-level safe entry point for deserializing any `Unpack` type on the stack.
pub fn unpack_root<T: Unpack>(f: impl FnOnce(Slot<'_>) -> Result<()>) -> Result<T> {
    unpack_root_reflect(f)
}

fn unpack_root_reflect<T: Reflect>(f: impl FnOnce(Slot<'_>) -> Result<()>) -> Result<T> {
    let mut uninit = MaybeUninit::<T>::uninit();
    let slot = Slot {
        inner: SlotInner::Uninit(PtrUninit::new(&mut uninit)),
        desc: T::DESC,
    };
    f(slot)?;
    Ok(unsafe { uninit.assume_init() })
}

#[doc(hidden)]
pub fn __peek_to_value<T: Reflect>(val: &T) -> Result<Value> {
    crate::convert::peek_to_value(Peek::new(val))
}

#[doc(hidden)]
pub fn __value_to_typed<T: Reflect>(val: Value) -> Result<T> {
    unpack_root_reflect(|slot| crate::convert::write_value_to_slot(val, slot))
}

#[doc(hidden)]
pub fn __missing_field_or_none<T: Reflect>(field_name: &str) -> Result<T> {
    if let TypeKind::Option(od) = T::DESC.kind {
        let mut uninit = MaybeUninit::<T>::uninit();
        unsafe {
            (od.init_none)(PtrUninit::new(&mut uninit));
            return Ok(uninit.assume_init());
        }
    }
    Err(Error::new(
        ErrorKind::MissingField,
        format!("missing field `{field_name}`"),
    ))
}

// ============================================================================
// Standard library Reflect + Pack + Unpack implementations
// ============================================================================

/// Shared `drop_in_place` helper for any `T`.
///
/// # Safety
/// `ptr` must point to a valid, initialized value of type `T`.
pub unsafe fn drop_erased<T>(mut ptr: PtrMut<'_>) {
    unsafe { ptr::drop_in_place(ptr.as_mut::<T>()) }
}

/// Shared `default_in_place` helper for any `T: Default`.
///
/// # Safety
/// `ptr` must be properly aligned and sized for `T`.
pub unsafe fn default_erased<T: Default>(ptr: PtrUninit<'_>) {
    unsafe {
        let _ = ptr.write(T::default());
    }
}

macro_rules! impl_prim {
    ($ty:ty, $kind:ident) => {
        impl Reflect for $ty {
            const DESC: &'static TypeDesc = &TypeDesc {
                name: stringify!($ty),
                size: mem::size_of::<$ty>(),
                align: mem::align_of::<$ty>(),
                kind: TypeKind::$kind,
                default_in_place: Some(default_erased::<$ty>),
                drop_in_place: drop_erased::<$ty>,
            };
        }
        impl Pack for $ty {}
        impl Unpack for $ty {}
    };
}

impl_prim!((), Unit);
impl_prim!(bool, Bool);
impl_prim!(char, Char);
impl_prim!(i8, I8);
impl_prim!(i16, I16);
impl_prim!(i32, I32);
impl_prim!(i64, I64);
impl_prim!(i128, I128);
impl_prim!(isize, Isize);
impl_prim!(u8, U8);
impl_prim!(u16, U16);
impl_prim!(u32, U32);
impl_prim!(u64, U64);
impl_prim!(u128, U128);
impl_prim!(usize, Usize);
impl_prim!(f32, F32);
impl_prim!(f64, F64);
impl_prim!(String, String);
impl_prim!(PathBuf, PathBuf);
impl_prim!(Value, Value);

impl Reflect for Cow<'static, str> {
    const DESC: &'static TypeDesc = &TypeDesc {
        name: "Cow<str>",
        size: mem::size_of::<Cow<'static, str>>(),
        align: mem::align_of::<Cow<'static, str>>(),
        kind: TypeKind::CowStr,
        default_in_place: Some(default_erased::<Cow<'static, str>>),
        drop_in_place: drop_erased::<Cow<'static, str>>,
    };
}
impl Pack for Cow<'static, str> {}
impl Unpack for Cow<'static, str> {}

// --- Option<T> ---

unsafe fn option_get<T: 'static>(ptr: PtrConst<'_>) -> Option<PtrConst<'_>> {
    unsafe { ptr.as_ref::<Option<T>>().as_ref().map(PtrConst::new) }
}

unsafe fn option_init_none<T>(ptr: PtrUninit<'_>) {
    unsafe {
        let _ = ptr.write(Option::<T>::None);
    }
}

unsafe fn option_init_some<T: Reflect>(
    ptr: PtrUninit<'_>,
    f: &mut dyn FnMut(Slot<'_>) -> Result<()>,
) -> Result<()> {
    let mut inner = MaybeUninit::<T>::uninit();
    let slot = Slot {
        inner: SlotInner::Uninit(PtrUninit::new(&mut inner)),
        desc: T::DESC,
    };
    f(slot)?;
    unsafe {
        let _ = ptr.write(Some(inner.assume_init()));
    }
    Ok(())
}

impl<T: Reflect> Reflect for Option<T> {
    const DESC: &'static TypeDesc = const {
        &TypeDesc {
            name: "Option",
            size: mem::size_of::<Option<T>>(),
            align: mem::align_of::<Option<T>>(),
            kind: TypeKind::Option(&OptionDesc {
                inner: desc_of::<T>,
                get: option_get::<T>,
                init_none: option_init_none::<T>,
                init_some: option_init_some::<T>,
            }),
            default_in_place: Some(default_erased::<Option<T>>),
            drop_in_place: drop_erased::<Option<T>>,
        }
    };
}
impl<T: Pack> Pack for Option<T> {}
impl<T: Unpack> Unpack for Option<T> {}

// --- Box<T> ---

unsafe fn box_get<T: 'static>(ptr: PtrConst<'_>) -> PtrConst<'_> {
    unsafe { PtrConst::new(ptr.as_ref::<Box<T>>().as_ref()) }
}

unsafe fn box_init<T: Reflect>(
    ptr: PtrUninit<'_>,
    f: &mut dyn FnMut(Slot<'_>) -> Result<()>,
) -> Result<()> {
    let mut inner = MaybeUninit::<T>::uninit();
    let slot = Slot {
        inner: SlotInner::Uninit(PtrUninit::new(&mut inner)),
        desc: T::DESC,
    };
    f(slot)?;
    unsafe {
        let _ = ptr.write(Box::new(inner.assume_init()));
    }
    Ok(())
}

impl<T: Reflect> Reflect for Box<T> {
    const DESC: &'static TypeDesc = const {
        &TypeDesc {
            name: "Box",
            size: mem::size_of::<Box<T>>(),
            align: mem::align_of::<Box<T>>(),
            kind: TypeKind::Boxed(&BoxDesc {
                inner: desc_of::<T>,
                get: box_get::<T>,
                init: box_init::<T>,
            }),
            default_in_place: None,
            drop_in_place: drop_erased::<Box<T>>,
        }
    };
}
impl<T: Pack> Pack for Box<T> {}
impl<T: Unpack> Unpack for Box<T> {}

// --- Vec<T> ---

unsafe fn vec_len<T>(ptr: PtrConst<'_>) -> usize {
    unsafe { ptr.as_ref::<Vec<T>>().len() }
}

unsafe fn vec_for_each<T: Reflect>(
    ptr: PtrConst<'_>,
    f: &mut dyn FnMut(Peek<'_>) -> Result<()>,
) -> Result<()> {
    let vec = unsafe { ptr.as_ref::<Vec<T>>() };
    for item in vec {
        f(Peek::new(item))?;
    }
    Ok(())
}

unsafe fn vec_push<T: Reflect>(
    mut ptr: PtrMut<'_>,
    f: &mut dyn FnMut(Slot<'_>) -> Result<()>,
) -> Result<()> {
    let mut elem = MaybeUninit::<T>::uninit();
    let slot = Slot {
        inner: SlotInner::Uninit(PtrUninit::new(&mut elem)),
        desc: T::DESC,
    };
    f(slot)?;
    unsafe {
        ptr.as_mut::<Vec<T>>().push(elem.assume_init());
    }
    Ok(())
}

impl<T: Reflect> Reflect for Vec<T> {
    const DESC: &'static TypeDesc = const {
        &TypeDesc {
            name: "Vec",
            size: mem::size_of::<Vec<T>>(),
            align: mem::align_of::<Vec<T>>(),
            kind: TypeKind::List(&ListDesc {
                elem: desc_of::<T>,
                len: vec_len::<T>,
                for_each: vec_for_each::<T>,
                init_empty: default_erased::<Vec<T>>,
                push_slot: vec_push::<T>,
            }),
            default_in_place: Some(default_erased::<Vec<T>>),
            drop_in_place: drop_erased::<Vec<T>>,
        }
    };
}
impl<T: Pack> Pack for Vec<T> {}
impl<T: Unpack> Unpack for Vec<T> {}

// --- BTreeSet<T> & HashSet<T> ---

unsafe fn btreeset_len<T>(ptr: PtrConst<'_>) -> usize {
    unsafe { ptr.as_ref::<BTreeSet<T>>().len() }
}

unsafe fn btreeset_for_each<T: Reflect>(
    ptr: PtrConst<'_>,
    f: &mut dyn FnMut(Peek<'_>) -> Result<()>,
) -> Result<()> {
    for item in unsafe { ptr.as_ref::<BTreeSet<T>>() } {
        f(Peek::new(item))?;
    }
    Ok(())
}

unsafe fn btreeset_push<T: Reflect + Ord>(
    mut ptr: PtrMut<'_>,
    f: &mut dyn FnMut(Slot<'_>) -> Result<()>,
) -> Result<()> {
    let mut elem = MaybeUninit::<T>::uninit();
    let slot = Slot {
        inner: SlotInner::Uninit(PtrUninit::new(&mut elem)),
        desc: T::DESC,
    };
    f(slot)?;
    unsafe {
        ptr.as_mut::<BTreeSet<T>>().insert(elem.assume_init());
    }
    Ok(())
}

impl<T: Reflect + Ord> Reflect for BTreeSet<T> {
    const DESC: &'static TypeDesc = const {
        &TypeDesc {
            name: "BTreeSet",
            size: mem::size_of::<BTreeSet<T>>(),
            align: mem::align_of::<BTreeSet<T>>(),
            kind: TypeKind::List(&ListDesc {
                elem: desc_of::<T>,
                len: btreeset_len::<T>,
                for_each: btreeset_for_each::<T>,
                init_empty: default_erased::<BTreeSet<T>>,
                push_slot: btreeset_push::<T>,
            }),
            default_in_place: Some(default_erased::<BTreeSet<T>>),
            drop_in_place: drop_erased::<BTreeSet<T>>,
        }
    };
}
impl<T: Pack + Ord> Pack for BTreeSet<T> {}
impl<T: Unpack + Ord> Unpack for BTreeSet<T> {}

unsafe fn hashset_len<T>(ptr: PtrConst<'_>) -> usize {
    unsafe { ptr.as_ref::<HashSet<T>>().len() }
}

unsafe fn hashset_for_each<T: Reflect>(
    ptr: PtrConst<'_>,
    f: &mut dyn FnMut(Peek<'_>) -> Result<()>,
) -> Result<()> {
    for item in unsafe { ptr.as_ref::<HashSet<T>>() } {
        f(Peek::new(item))?;
    }
    Ok(())
}

unsafe fn hashset_push<T: Reflect + Eq + Hash>(
    mut ptr: PtrMut<'_>,
    f: &mut dyn FnMut(Slot<'_>) -> Result<()>,
) -> Result<()> {
    let mut elem = MaybeUninit::<T>::uninit();
    let slot = Slot {
        inner: SlotInner::Uninit(PtrUninit::new(&mut elem)),
        desc: T::DESC,
    };
    f(slot)?;
    unsafe {
        ptr.as_mut::<HashSet<T>>().insert(elem.assume_init());
    }
    Ok(())
}

impl<T: Reflect + Eq + Hash> Reflect for HashSet<T> {
    const DESC: &'static TypeDesc = const {
        &TypeDesc {
            name: "HashSet",
            size: mem::size_of::<HashSet<T>>(),
            align: mem::align_of::<HashSet<T>>(),
            kind: TypeKind::List(&ListDesc {
                elem: desc_of::<T>,
                len: hashset_len::<T>,
                for_each: hashset_for_each::<T>,
                init_empty: default_erased::<HashSet<T>>,
                push_slot: hashset_push::<T>,
            }),
            default_in_place: Some(default_erased::<HashSet<T>>),
            drop_in_place: drop_erased::<HashSet<T>>,
        }
    };
}
impl<T: Pack + Eq + Hash> Pack for HashSet<T> {}
impl<T: Unpack + Eq + Hash> Unpack for HashSet<T> {}

// --- BTreeMap<String, V> & HashMap<String, V> ---

unsafe fn btreemap_len<V>(ptr: PtrConst<'_>) -> usize {
    unsafe { ptr.as_ref::<BTreeMap<String, V>>().len() }
}

unsafe fn btreemap_for_each<V: Reflect>(
    ptr: PtrConst<'_>,
    f: &mut dyn FnMut(&str, Peek<'_>) -> Result<()>,
) -> Result<()> {
    for (k, v) in unsafe { ptr.as_ref::<BTreeMap<String, V>>() } {
        f(k.as_str(), Peek::new(v))?;
    }
    Ok(())
}

unsafe fn btreemap_insert<V: Reflect>(
    mut ptr: PtrMut<'_>,
    key: String,
    f: &mut dyn FnMut(Slot<'_>) -> Result<()>,
) -> Result<()> {
    let mut val = MaybeUninit::<V>::uninit();
    let slot = Slot {
        inner: SlotInner::Uninit(PtrUninit::new(&mut val)),
        desc: V::DESC,
    };
    f(slot)?;
    unsafe {
        ptr.as_mut::<BTreeMap<String, V>>()
            .insert(key, val.assume_init());
    }
    Ok(())
}

impl<V: Reflect> Reflect for BTreeMap<String, V> {
    const DESC: &'static TypeDesc = const {
        &TypeDesc {
            name: "BTreeMap",
            size: mem::size_of::<BTreeMap<String, V>>(),
            align: mem::align_of::<BTreeMap<String, V>>(),
            kind: TypeKind::Map(&MapDesc {
                val: desc_of::<V>,
                len: btreemap_len::<V>,
                for_each: btreemap_for_each::<V>,
                init_empty: default_erased::<BTreeMap<String, V>>,
                insert_slot: btreemap_insert::<V>,
            }),
            default_in_place: Some(default_erased::<BTreeMap<String, V>>),
            drop_in_place: drop_erased::<BTreeMap<String, V>>,
        }
    };
}
impl<V: Pack> Pack for BTreeMap<String, V> {}
impl<V: Unpack> Unpack for BTreeMap<String, V> {}

unsafe fn hashmap_len<V>(ptr: PtrConst<'_>) -> usize {
    unsafe { ptr.as_ref::<HashMap<String, V>>().len() }
}

unsafe fn hashmap_for_each<V: Reflect>(
    ptr: PtrConst<'_>,
    f: &mut dyn FnMut(&str, Peek<'_>) -> Result<()>,
) -> Result<()> {
    for (k, v) in unsafe { ptr.as_ref::<HashMap<String, V>>() } {
        f(k.as_str(), Peek::new(v))?;
    }
    Ok(())
}

unsafe fn hashmap_insert<V: Reflect>(
    mut ptr: PtrMut<'_>,
    key: String,
    f: &mut dyn FnMut(Slot<'_>) -> Result<()>,
) -> Result<()> {
    let mut val = MaybeUninit::<V>::uninit();
    let slot = Slot {
        inner: SlotInner::Uninit(PtrUninit::new(&mut val)),
        desc: V::DESC,
    };
    f(slot)?;
    unsafe {
        ptr.as_mut::<HashMap<String, V>>()
            .insert(key, val.assume_init());
    }
    Ok(())
}

impl<V: Reflect> Reflect for HashMap<String, V> {
    const DESC: &'static TypeDesc = const {
        &TypeDesc {
            name: "HashMap",
            size: mem::size_of::<HashMap<String, V>>(),
            align: mem::align_of::<HashMap<String, V>>(),
            kind: TypeKind::Map(&MapDesc {
                val: desc_of::<V>,
                len: hashmap_len::<V>,
                for_each: hashmap_for_each::<V>,
                init_empty: default_erased::<HashMap<String, V>>,
                insert_slot: hashmap_insert::<V>,
            }),
            default_in_place: Some(default_erased::<HashMap<String, V>>),
            drop_in_place: drop_erased::<HashMap<String, V>>,
        }
    };
}
impl<V: Pack> Pack for HashMap<String, V> {}
impl<V: Unpack> Unpack for HashMap<String, V> {}

// --- Fixed Arrays [T; N] ---

unsafe fn array_for_each<T: Reflect, const N: usize>(
    ptr: PtrConst<'_>,
    f: &mut dyn FnMut(Peek<'_>) -> Result<()>,
) -> Result<()> {
    for item in unsafe { ptr.as_ref::<[T; N]>() } {
        f(Peek::new(item))?;
    }
    Ok(())
}

unsafe fn array_init<T: Reflect, const N: usize>(
    ptr: PtrUninit<'_>,
    f: &mut dyn FnMut(usize, Slot<'_>) -> Result<()>,
) -> Result<()> {
    struct ArrayGuard<T, const N: usize> {
        buf: [MaybeUninit<T>; N],
        init_count: usize,
    }
    impl<T, const N: usize> Drop for ArrayGuard<T, N> {
        fn drop(&mut self) {
            for item in &mut self.buf[..self.init_count] {
                unsafe { item.assume_init_drop() };
            }
        }
    }
    let mut guard = ArrayGuard::<T, N> {
        buf: [const { MaybeUninit::uninit() }; N],
        init_count: 0,
    };
    for i in 0..N {
        let slot = Slot {
            inner: SlotInner::Uninit(PtrUninit::new(&mut guard.buf[i])),
            desc: T::DESC,
        };
        f(i, slot)?;
        guard.init_count += 1;
    }
    let completed = unsafe {
        let arr = ptr::read(&guard.buf as *const [MaybeUninit<T>; N] as *const [T; N]);
        mem::forget(guard);
        arr
    };
    unsafe {
        let _ = ptr.write(completed);
    }
    Ok(())
}

impl<T: Reflect, const N: usize> Reflect for [T; N] {
    const DESC: &'static TypeDesc = const {
        &TypeDesc {
            name: "Array",
            size: mem::size_of::<[T; N]>(),
            align: mem::align_of::<[T; N]>(),
            kind: TypeKind::Array(&ArrayDesc {
                elem: desc_of::<T>,
                len: N,
                for_each: array_for_each::<T, N>,
                init_from: array_init::<T, N>,
            }),
            default_in_place: None,
            drop_in_place: drop_erased::<[T; N]>,
        }
    };
}
impl<T: Pack, const N: usize> Pack for [T; N] {}
impl<T: Unpack, const N: usize> Unpack for [T; N] {}

// --- Tuples (A, B) .. (A, B, C, D) ---

unsafe fn tuple2_for_each<A: Reflect, B: Reflect>(
    ptr: PtrConst<'_>,
    f: &mut dyn FnMut(Peek<'_>) -> Result<()>,
) -> Result<()> {
    let t = unsafe { ptr.as_ref::<(A, B)>() };
    f(Peek::new(&t.0))?;
    f(Peek::new(&t.1))
}

unsafe fn tuple2_init<A: Reflect, B: Reflect>(
    ptr: PtrUninit<'_>,
    f: &mut dyn FnMut(usize, Slot<'_>) -> Result<()>,
) -> Result<()> {
    let mut a = MaybeUninit::<A>::uninit();
    f(
        0,
        Slot {
            inner: SlotInner::Uninit(PtrUninit::new(&mut a)),
            desc: A::DESC,
        },
    )?;
    let a = unsafe { a.assume_init() };
    let mut b = MaybeUninit::<B>::uninit();
    f(
        1,
        Slot {
            inner: SlotInner::Uninit(PtrUninit::new(&mut b)),
            desc: B::DESC,
        },
    )?;
    let b = unsafe { b.assume_init() };
    unsafe {
        let _ = ptr.write((a, b));
    }
    Ok(())
}

impl<A: Reflect, B: Reflect> Reflect for (A, B) {
    const DESC: &'static TypeDesc = const {
        &TypeDesc {
            name: "Tuple2",
            size: mem::size_of::<(A, B)>(),
            align: mem::align_of::<(A, B)>(),
            kind: TypeKind::Tuple(&TupleDesc {
                elems: &[desc_of::<A>, desc_of::<B>],
                for_each: tuple2_for_each::<A, B>,
                init_from: tuple2_init::<A, B>,
            }),
            default_in_place: None,
            drop_in_place: drop_erased::<(A, B)>,
        }
    };
}
impl<A: Pack, B: Pack> Pack for (A, B) {}
impl<A: Unpack, B: Unpack> Unpack for (A, B) {}

unsafe fn tuple3_for_each<A: Reflect, B: Reflect, C: Reflect>(
    ptr: PtrConst<'_>,
    f: &mut dyn FnMut(Peek<'_>) -> Result<()>,
) -> Result<()> {
    let t = unsafe { ptr.as_ref::<(A, B, C)>() };
    f(Peek::new(&t.0))?;
    f(Peek::new(&t.1))?;
    f(Peek::new(&t.2))
}

unsafe fn tuple3_init<A: Reflect, B: Reflect, C: Reflect>(
    ptr: PtrUninit<'_>,
    f: &mut dyn FnMut(usize, Slot<'_>) -> Result<()>,
) -> Result<()> {
    let mut a = MaybeUninit::<A>::uninit();
    f(
        0,
        Slot {
            inner: SlotInner::Uninit(PtrUninit::new(&mut a)),
            desc: A::DESC,
        },
    )?;
    let a = unsafe { a.assume_init() };
    let mut b = MaybeUninit::<B>::uninit();
    f(
        1,
        Slot {
            inner: SlotInner::Uninit(PtrUninit::new(&mut b)),
            desc: B::DESC,
        },
    )?;
    let b = unsafe { b.assume_init() };
    let mut c = MaybeUninit::<C>::uninit();
    f(
        2,
        Slot {
            inner: SlotInner::Uninit(PtrUninit::new(&mut c)),
            desc: C::DESC,
        },
    )?;
    let c = unsafe { c.assume_init() };
    unsafe {
        let _ = ptr.write((a, b, c));
    }
    Ok(())
}

impl<A: Reflect, B: Reflect, C: Reflect> Reflect for (A, B, C) {
    const DESC: &'static TypeDesc = const {
        &TypeDesc {
            name: "Tuple3",
            size: mem::size_of::<(A, B, C)>(),
            align: mem::align_of::<(A, B, C)>(),
            kind: TypeKind::Tuple(&TupleDesc {
                elems: &[desc_of::<A>, desc_of::<B>, desc_of::<C>],
                for_each: tuple3_for_each::<A, B, C>,
                init_from: tuple3_init::<A, B, C>,
            }),
            default_in_place: None,
            drop_in_place: drop_erased::<(A, B, C)>,
        }
    };
}
impl<A: Pack, B: Pack, C: Pack> Pack for (A, B, C) {}
impl<A: Unpack, B: Unpack, C: Unpack> Unpack for (A, B, C) {}

unsafe fn tuple4_for_each<A: Reflect, B: Reflect, C: Reflect, D: Reflect>(
    ptr: PtrConst<'_>,
    f: &mut dyn FnMut(Peek<'_>) -> Result<()>,
) -> Result<()> {
    let t = unsafe { ptr.as_ref::<(A, B, C, D)>() };
    f(Peek::new(&t.0))?;
    f(Peek::new(&t.1))?;
    f(Peek::new(&t.2))?;
    f(Peek::new(&t.3))
}

unsafe fn tuple4_init<A: Reflect, B: Reflect, C: Reflect, D: Reflect>(
    ptr: PtrUninit<'_>,
    f: &mut dyn FnMut(usize, Slot<'_>) -> Result<()>,
) -> Result<()> {
    let mut a = MaybeUninit::<A>::uninit();
    f(
        0,
        Slot {
            inner: SlotInner::Uninit(PtrUninit::new(&mut a)),
            desc: A::DESC,
        },
    )?;
    let a = unsafe { a.assume_init() };
    let mut b = MaybeUninit::<B>::uninit();
    f(
        1,
        Slot {
            inner: SlotInner::Uninit(PtrUninit::new(&mut b)),
            desc: B::DESC,
        },
    )?;
    let b = unsafe { b.assume_init() };
    let mut c = MaybeUninit::<C>::uninit();
    f(
        2,
        Slot {
            inner: SlotInner::Uninit(PtrUninit::new(&mut c)),
            desc: C::DESC,
        },
    )?;
    let c = unsafe { c.assume_init() };
    let mut d = MaybeUninit::<D>::uninit();
    f(
        3,
        Slot {
            inner: SlotInner::Uninit(PtrUninit::new(&mut d)),
            desc: D::DESC,
        },
    )?;
    let d = unsafe { d.assume_init() };
    unsafe {
        let _ = ptr.write((a, b, c, d));
    }
    Ok(())
}

impl<A: Reflect, B: Reflect, C: Reflect, D: Reflect> Reflect for (A, B, C, D) {
    const DESC: &'static TypeDesc = const {
        &TypeDesc {
            name: "Tuple4",
            size: mem::size_of::<(A, B, C, D)>(),
            align: mem::align_of::<(A, B, C, D)>(),
            kind: TypeKind::Tuple(&TupleDesc {
                elems: &[desc_of::<A>, desc_of::<B>, desc_of::<C>, desc_of::<D>],
                for_each: tuple4_for_each::<A, B, C, D>,
                init_from: tuple4_init::<A, B, C, D>,
            }),
            default_in_place: None,
            drop_in_place: drop_erased::<(A, B, C, D)>,
        }
    };
}
impl<A: Pack, B: Pack, C: Pack, D: Pack> Pack for (A, B, C, D) {}
impl<A: Unpack, B: Unpack, C: Unpack, D: Unpack> Unpack for (A, B, C, D) {}
