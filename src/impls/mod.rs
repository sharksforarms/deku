mod bool;
mod ipaddr;
mod nonzero;
mod option;
mod primitive;
mod slice;
mod tuple;
mod unit;

#[cfg(feature = "alloc")]
mod vec;

#[cfg(all(feature = "alloc", target_has_atomic = "ptr"))]
mod arc;

#[cfg(feature = "alloc")]
mod cow;

#[cfg(feature = "alloc")]
mod cstring;

#[cfg(feature = "std")]
mod hashmap;

#[cfg(feature = "std")]
mod hashset;

#[cfg(feature = "alloc")]
mod boxed;

/// The number of elements to reserve memory for before a read of `count`
/// elements. The input can give `count`, so it is limited to 1 MiB, and a
/// longer container grows as it is read.
#[cfg(feature = "alloc")]
fn initial_capacity<T>(count: usize) -> usize {
    const MAX_BYTES: usize = 1 << 20;
    count.min(MAX_BYTES / core::mem::size_of::<T>().max(1))
}
