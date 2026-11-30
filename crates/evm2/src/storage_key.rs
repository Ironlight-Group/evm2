use crate::interpreter::Word;
use alloy_primitives::{
    Address, FixedBytes, U256,
    map::{AddressMap, FbBuildHasher, HashMap, HashSet, U256Map},
};
use core::{
    cmp::Ordering,
    hash::{Hash, Hasher},
    mem,
};

/// Owner of persistent storage.
pub type AccountKey = Address;

/// Position of a storage word within its account. Not the 32-byte [`Word`] value type.
pub type WordIndex = U256;

/// Hash map keyed by storage owner.
pub type AccountKeyMap<V> = AddressMap<V>;

/// Hash map keyed by word position.
pub type WordIndexMap<V> = U256Map<V>;

const WORD_INDEX_LEN: usize = mem::size_of::<WordIndex>();
const STORAGE_KEY_LEN: usize = mem::size_of::<StorageKey>();

/// Hash map keyed by storage account and word.
pub type StorageKeyMap<V> = HashMap<StorageKey, V, FbBuildHasher<STORAGE_KEY_LEN>>;

/// Hash set keyed by storage account and word.
pub type StorageKeySet = HashSet<StorageKey, FbBuildHasher<STORAGE_KEY_LEN>>;

/// Storage key for account and word pairs.
#[derive(Clone, Copy, Debug, Default, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[repr(C)]
pub struct StorageKey {
    account: AccountKey,
    /// Big-endian, so the bytes compare like the numeric word index.
    word: FixedBytes<WORD_INDEX_LEN>,
}

const _: () = assert!(STORAGE_KEY_LEN == mem::size_of::<AccountKey>() + WORD_INDEX_LEN);

impl StorageKey {
    /// Creates a storage key from an account and a word index.
    #[inline]
    pub const fn new(account: AccountKey, word: WordIndex) -> Self {
        Self { account, word: FixedBytes(word.to_be_bytes()) }
    }

    /// Creates the storage key the interpreter addresses with an account address and a slot.
    #[inline]
    pub const fn from_slot(address: &Address, slot: &Word) -> Self {
        Self::new(account_key(address), word_index(slot))
    }

    /// Returns the account.
    #[inline]
    pub const fn account(self) -> AccountKey {
        self.account
    }

    /// Returns the word index.
    #[inline]
    pub const fn word(self) -> WordIndex {
        WordIndex::from_be_bytes(self.word.0)
    }

    #[inline]
    const fn as_fixed_bytes(&self) -> &FixedBytes<STORAGE_KEY_LEN> {
        // SAFETY: `StorageKey` is `repr(C)` and contains exactly an `AccountKey` followed by the
        // word bytes; both are transparent fixed-byte wrappers, and the size assertion above
        // rules out padding.
        unsafe { &*(core::ptr::from_ref(self).cast::<FixedBytes<STORAGE_KEY_LEN>>()) }
    }
}

/// Returns the storage owner of the account the interpreter addresses.
#[inline]
pub const fn account_key(address: &Address) -> AccountKey {
    *address
}

/// Returns the word index of the slot the interpreter addresses.
#[inline]
pub const fn word_index(slot: &Word) -> WordIndex {
    *slot
}

impl PartialEq for StorageKey {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.as_fixed_bytes() == other.as_fixed_bytes()
    }
}

/// Orders by account, then by word: the big-endian word bytes compare like the numeric index.
impl Ord for StorageKey {
    #[inline]
    fn cmp(&self, other: &Self) -> Ordering {
        self.as_fixed_bytes().cmp(other.as_fixed_bytes())
    }
}

impl PartialOrd for StorageKey {
    #[inline]
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Hash for StorageKey {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write(self.as_fixed_bytes().as_slice());
    }
}
