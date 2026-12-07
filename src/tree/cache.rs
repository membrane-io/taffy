//! A cache for storing the results of layout computation
use crate::geometry::Size;
use crate::style::AvailableSpace;
use crate::tree::{LayoutOutput, RunMode};

/// The number of size results that the cache of one node keeps.
///
/// In one layout, a flexbox parent can ask a node for its size with more than 9 different inputs.
/// For example, it asks with a known width and a definite available height, and then with the same
/// known width and a max-content available height. When the cache keeps fewer results than that,
/// each new result removes a result that the next query needs, and taffy measures the subtree
/// again. In the gaze JSX tests, 90% of the nodes read 12 or fewer of their results before the next
/// clear of the cache.
const CACHE_SIZE: usize = 12;

// `Cache::measure_count` is a `u8`.
const _: () = assert!(CACHE_SIZE <= u8::MAX as usize);

/// The bit pattern that holds `None` in a known dimension of [`CacheInputs`].
///
/// This pattern and the two patterns below are NaN values. `encode_number` replaces each NaN input
/// with `f32::NAN`, so a number never has one of these patterns.
const NONE_BITS: u32 = 0x7fc0_0001;
/// The bit pattern that holds `AvailableSpace::MinContent` in [`CacheInputs`].
const MIN_CONTENT_BITS: u32 = 0x7fc0_0002;
/// The bit pattern that holds `AvailableSpace::MaxContent` in [`CacheInputs`].
const MAX_CONTENT_BITS: u32 = 0x7fc0_0003;

/// The bit pattern of `value`. Each NaN gets the pattern of `f32::NAN`.
fn encode_number(value: f32) -> u32 {
    if value.is_nan() {
        f32::NAN.to_bits()
    } else {
        value.to_bits()
    }
}

/// The inputs of one layout request: the known dimensions and the available space.
///
/// Each value is one `f32` bit pattern. An `Option<f32>` and an `AvailableSpace` each use 8 bytes,
/// so this type uses 16 bytes in place of 32.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize))]
struct CacheInputs {
    /// The known dimensions. `NONE_BITS` holds `None`.
    known_dimensions: Size<u32>,
    /// The available space. `MIN_CONTENT_BITS` and `MAX_CONTENT_BITS` hold the two variants that
    /// are not a number.
    available_space: Size<u32>,
}

impl CacheInputs {
    /// The inputs with all values zero, for a slot that holds no entry.
    const ZERO: Self =
        Self { known_dimensions: Size { width: 0, height: 0 }, available_space: Size { width: 0, height: 0 } };

    /// Encode the inputs of one request.
    fn new(known_dimensions: Size<Option<f32>>, available_space: Size<AvailableSpace>) -> Self {
        Self {
            known_dimensions: known_dimensions.map(|known| known.map_or(NONE_BITS, encode_number)),
            available_space: available_space.map(|space| match space {
                AvailableSpace::Definite(value) => encode_number(value),
                AvailableSpace::MinContent => MIN_CONTENT_BITS,
                AvailableSpace::MaxContent => MAX_CONTENT_BITS,
            }),
        }
    }

    /// Decode the known dimensions.
    fn known_dimensions(self) -> Size<Option<f32>> {
        self.known_dimensions.map(|bits| if bits == NONE_BITS { None } else { Some(f32::from_bits(bits)) })
    }

    /// Decode the available space.
    fn available_space(self) -> Size<AvailableSpace> {
        self.available_space.map(|bits| match bits {
            MIN_CONTENT_BITS => AvailableSpace::MinContent,
            MAX_CONTENT_BITS => AvailableSpace::MaxContent,
            _ => AvailableSpace::Definite(f32::from_bits(bits)),
        })
    }

    /// Whether the decoded values are equal to `known_dimensions` and `available_space`, with the
    /// `f32` equality.
    fn equals(self, known_dimensions: Size<Option<f32>>, available_space: Size<AvailableSpace>) -> bool {
        self.known_dimensions() == known_dimensions && self.available_space() == available_space
    }
}

/// Cached intermediate layout results
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize))]
pub(crate) struct CacheEntry<T> {
    /// The known dimensions of the node and the available space of the request
    inputs: CacheInputs,
    /// The cached size and baselines of the item
    content: T,
}

impl CacheEntry<Size<f32>> {
    /// A slot that holds no entry.
    const EMPTY: Self = Self { inputs: CacheInputs::ZERO, content: Size { width: 0.0, height: 0.0 } };
}

impl<T> CacheEntry<T> {
    /// Whether this entry, with the size `cached_size`, is the result of a request with
    /// `known_dimensions` and `available_space`.
    fn answers(
        &self,
        cached_size: Size<f32>,
        known_dimensions: Size<Option<f32>>,
        available_space: Size<AvailableSpace>,
    ) -> bool {
        let entry_known = self.inputs.known_dimensions();
        let entry_space = self.inputs.available_space();
        axis_answers(
            known_dimensions.width,
            entry_known.width,
            cached_size.width,
            entry_space.width,
            available_space.width,
        ) && axis_answers(
            known_dimensions.height,
            entry_known.height,
            cached_size.height,
            entry_space.height,
            available_space.height,
        )
    }
}

/// Whether a cache entry answers a request on one axis.
///
/// A request with a known size can use an entry whose size on the axis is equal. An entry that was
/// computed in a min-content space is the exception: its descendants were laid out in the
/// min-content space too. A child that is narrower than the node then wraps its text at the
/// min-content width, so its height differs from the height for the known size.
fn axis_answers(
    known: Option<f32>,
    entry_known: Option<f32>,
    cached_size: f32,
    entry_space: AvailableSpace,
    space: AvailableSpace,
) -> bool {
    let size_matches = known == Some(cached_size) && entry_space != AvailableSpace::MinContent;
    (known == entry_known || size_matches) && (known.is_some() || entry_space.is_roughly_equal(space))
}

/// A cache for caching the results of a sizing a Grid Item or Flexbox Item
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize))]
pub struct Cache {
    /// The cache entry for the node's final layout
    final_layout_entry: Option<CacheEntry<LayoutOutput>>,
    /// The cache entries for the node's preliminary size measurements, newest first. Only the
    /// first `measure_count` entries hold a result.
    measure_entries: [CacheEntry<Size<f32>>; CACHE_SIZE],
    /// The number of entries in `measure_entries` that hold a result
    measure_count: u8,
    /// Tracks if all cache entries are empty
    is_empty: bool,
}

impl Default for Cache {
    fn default() -> Self {
        Self::new()
    }
}

impl Cache {
    /// Create a new empty cache
    pub const fn new() -> Self {
        Self {
            final_layout_entry: None,
            measure_entries: [CacheEntry::EMPTY; CACHE_SIZE],
            measure_count: 0,
            is_empty: true,
        }
    }

    /// The measure entries that hold a result, newest first
    fn measure_results(&self) -> &[CacheEntry<Size<f32>>] {
        &self.measure_entries[..usize::from(self.measure_count)]
    }

    /// Try to retrieve a cached result from the cache
    #[inline]
    pub fn get(
        &self,
        known_dimensions: Size<Option<f32>>,
        available_space: Size<AvailableSpace>,
        run_mode: RunMode,
    ) -> Option<LayoutOutput> {
        match run_mode {
            RunMode::PerformLayout => self
                .final_layout_entry
                .filter(|entry| entry.answers(entry.content.size, known_dimensions, available_space))
                .map(|e| e.content),
            RunMode::ComputeSize => self
                .measure_results()
                .iter()
                .find(|entry| entry.answers(entry.content, known_dimensions, available_space))
                .map(|entry| LayoutOutput::from_outer_size(entry.content)),
            RunMode::PerformHiddenLayout => None,
        }
    }

    /// Store a computed size in the cache
    pub fn store(
        &mut self,
        known_dimensions: Size<Option<f32>>,
        available_space: Size<AvailableSpace>,
        run_mode: RunMode,
        layout_output: LayoutOutput,
    ) {
        let inputs = CacheInputs::new(known_dimensions, available_space);
        match run_mode {
            RunMode::PerformLayout => {
                self.is_empty = false;
                self.final_layout_entry = Some(CacheEntry { inputs, content: layout_output })
            }
            RunMode::ComputeSize => {
                self.is_empty = false;
                let entry = CacheEntry { inputs, content: layout_output.size };
                // A result for the same inputs replaces the old result. Else the new result goes
                // first, and when the cache is full, the oldest result goes out of the cache.
                let same_inputs =
                    self.measure_results().iter().position(|old| old.inputs.equals(known_dimensions, available_space));
                match same_inputs {
                    Some(index) => self.measure_entries[index] = entry,
                    None => {
                        let count = (usize::from(self.measure_count) + 1).min(CACHE_SIZE);
                        self.measure_count = count as u8;
                        self.measure_entries[..count].rotate_right(1);
                        self.measure_entries[0] = entry;
                    }
                }
            }
            RunMode::PerformHiddenLayout => {}
        }
    }

    /// Clear all cache entries and reports clear operation outcome ([`ClearState`])
    pub fn clear(&mut self) -> ClearState {
        if self.is_empty {
            return ClearState::AlreadyEmpty;
        }
        self.is_empty = true;
        self.final_layout_entry = None;
        self.measure_entries = [CacheEntry::EMPTY; CACHE_SIZE];
        self.measure_count = 0;
        ClearState::Cleared
    }

    /// Returns true if all cache entries are None, else false
    pub fn is_empty(&self) -> bool {
        self.final_layout_entry.is_none() && self.measure_count == 0
    }
}

/// Clear operation outcome. See [`Cache::clear`]
pub enum ClearState {
    /// Cleared some values
    Cleared,
    /// Everything was already cleared
    AlreadyEmpty,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size_request(width: f32) -> (Size<Option<f32>>, Size<AvailableSpace>) {
        (
            Size { width: Some(width), height: None },
            Size { width: AvailableSpace::Definite(width), height: AvailableSpace::MaxContent },
        )
    }

    fn store_size(cache: &mut Cache, width: f32, height: f32) {
        let (known, space) = size_request(width);
        cache.store(known, space, RunMode::ComputeSize, LayoutOutput::from_outer_size(Size { width, height }));
    }

    fn cached_size(cache: &Cache, width: f32) -> Option<Size<f32>> {
        let (known, space) = size_request(width);
        cache.get(known, space, RunMode::ComputeSize).map(|output| output.size)
    }

    // Each value that a request can contain decodes to the same value.
    #[test]
    fn inputs_decode_to_the_encoded_values() {
        let numbers = [0.0, -0.0, 1.5, -7.25, f32::INFINITY, f32::NEG_INFINITY, f32::MAX, f32::MIN_POSITIVE];
        for number in numbers {
            let known = Size { width: Some(number), height: None };
            let space = Size { width: AvailableSpace::Definite(number), height: AvailableSpace::MinContent };
            let inputs = CacheInputs::new(known, space);
            assert_eq!(inputs.known_dimensions().width.map(f32::to_bits), Some(number.to_bits()));
            assert_eq!(inputs.known_dimensions().height, None);
            assert_eq!(inputs.available_space().width, AvailableSpace::Definite(number));
            assert_eq!(inputs.available_space().height, AvailableSpace::MinContent);
        }
        let max_content = Size { width: AvailableSpace::MaxContent, height: AvailableSpace::MaxContent };
        assert_eq!(CacheInputs::new(Size::NONE, max_content).available_space(), max_content);
    }

    // A NaN with the payload of a tag stays a number, so it never reads as `None` or as min-content.
    #[test]
    fn a_nan_input_stays_a_number() {
        let nan = f32::from_bits(NONE_BITS);
        let space = Size {
            width: AvailableSpace::Definite(f32::from_bits(MIN_CONTENT_BITS)),
            height: AvailableSpace::MaxContent,
        };
        let inputs = CacheInputs::new(Size { width: Some(nan), height: None }, space);
        assert!(inputs.known_dimensions().width.is_some_and(f32::is_nan));
        assert!(matches!(inputs.available_space().width, AvailableSpace::Definite(value) if value.is_nan()));
    }

    // A full cache drops the oldest result and keeps the newest `CACHE_SIZE` results.
    #[test]
    fn a_full_cache_drops_the_oldest_result() {
        let mut cache = Cache::new();
        for width in 0..=CACHE_SIZE {
            store_size(&mut cache, width as f32, 1.0);
        }
        assert_eq!(cached_size(&cache, 0.0), None, "the oldest result must leave the cache");
        for width in 1..=CACHE_SIZE {
            assert!(cached_size(&cache, width as f32).is_some(), "the cache must keep the result for width {width}");
        }
    }

    // A result for the same inputs replaces the old result and does not use a second slot.
    #[test]
    fn a_result_for_the_same_inputs_replaces_the_old_result() {
        let mut cache = Cache::new();
        store_size(&mut cache, 0.0, 1.0);
        store_size(&mut cache, 1.0, 1.0);
        store_size(&mut cache, 0.0, 2.0);
        assert_eq!(cache.measure_results().len(), 2);
        assert_eq!(cached_size(&cache, 0.0), Some(Size { width: 0.0, height: 2.0 }));
    }

    #[test]
    fn a_size_entry_uses_24_bytes() {
        assert_eq!(core::mem::size_of::<CacheEntry<Size<f32>>>(), 24);
    }
}
