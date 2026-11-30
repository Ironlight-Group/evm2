use crate::interpreter::Word;
use alloy_primitives::{
    Address,
    map::{HashMap, HashSet},
};

/// Owner of persistent storage: an account id, big-endian in the last 4 bytes of the address.
pub type AccountKey = u32;

/// Position of a storage word within its account. Not the 32-byte [`Word`] value type.
pub type WordIndex = u32;

/// Hash map keyed by storage owner.
pub type AccountKeyMap<V> = HashMap<AccountKey, V>;

/// Hash map keyed by word position.
pub type WordIndexMap<V> = HashMap<WordIndex, V>;

/// Hash map keyed by storage account and word.
pub type StorageKeyMap<V> = HashMap<StorageKey, V>;

/// Hash set keyed by storage account and word.
pub type StorageKeySet = HashSet<StorageKey>;

/// Storage key for account and word pairs. Orders by account, then by word.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct StorageKey {
    account: AccountKey,
    word: WordIndex,
}

impl StorageKey {
    /// Creates a storage key from an account and a word index.
    #[inline]
    pub const fn new(account: AccountKey, word: WordIndex) -> Self {
        Self { account, word }
    }

    /// Returns the account.
    #[inline]
    pub const fn account(self) -> AccountKey {
        self.account
    }

    /// Returns the word index.
    #[inline]
    pub const fn word(self) -> WordIndex {
        self.word
    }
}

/// A slot the interpreter addressed past the last storage word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("slot {0} is past storage word {max}", max = WordIndex::MAX)]
pub struct SlotOutOfRange(pub Word);

/// Returns the storage owner of the account the interpreter addresses.
#[inline]
pub const fn account_key(address: &Address) -> AccountKey {
    let [.., a, b, c, d] = address.0.0;
    AccountKey::from_be_bytes([a, b, c, d])
}

/// Returns the word index of a slot held in the state overlay.
///
/// # Panics
/// When the slot is past the last storage word, which a slot loaded into the overlay never is.
#[inline]
pub(crate) fn loaded_word_index(slot: &Word) -> WordIndex {
    word_index(slot).expect("the state overlay refuses slots past the last storage word")
}

/// Returns the word index of the slot the interpreter addresses.
///
/// # Errors
/// [`SlotOutOfRange`] when the slot is past the last storage word.
#[inline]
pub fn word_index(slot: &Word) -> Result<WordIndex, SlotOutOfRange> {
    WordIndex::try_from(*slot).map_err(|_| SlotOutOfRange(*slot))
}
