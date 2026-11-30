//! Flat storage keys: the account id and word index that name persistent storage, their encoding,
//! and every translation from the interpreter's address and slot to them.

use crate::{
    DatabaseError,
    evm::{DbResult, DynDatabase, StorageOverlay, Tracked},
    interpreter::Word,
};
use alloy_primitives::{Address, map::HashMap};

/// Owner of persistent storage: an account id, big-endian in the last 4 bytes of the address.
pub type AccountKey = u32;

/// Position of a storage word within its account. Not the 32-byte [`Word`] value type.
pub type WordIndex = u32;

/// Hash map keyed by storage owner.
pub type AccountKeyMap<V> = HashMap<AccountKey, V>;

/// Hash map keyed by word position.
pub type WordIndexMap<V> = HashMap<WordIndex, V>;

/// Encoded width of an [`AccountKey`].
pub const ACCOUNT_KEY_LEN: usize = size_of::<AccountKey>();

/// Encoded width of a [`WordIndex`].
pub const WORD_INDEX_LEN: usize = size_of::<WordIndex>();

/// Storage key for account and word pairs.
///
/// Orders by account, then by word, which is the byte order of [`Self::to_be_bytes`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct StorageKey {
    account: AccountKey,
    word: WordIndex,
}

impl StorageKey {
    /// Encoded width: the account, then the word.
    pub const ENCODED_LEN: usize = ACCOUNT_KEY_LEN + WORD_INDEX_LEN;

    /// Creates a storage key from an account and a word index.
    #[inline]
    pub const fn new(account: AccountKey, word: WordIndex) -> Self {
        Self { account, word }
    }

    /// Returns the key of the slot the interpreter addresses in `address`.
    ///
    /// # Errors
    /// [`SlotOutOfRange`] when the slot is past the last storage word.
    #[inline]
    pub fn from_slot(address: &Address, slot: &Word) -> Result<Self, SlotOutOfRange> {
        Ok(Self::new(account_key(address), word_index(slot)?))
    }

    /// Returns the key of a slot of `address` held in the state overlay.
    ///
    /// # Panics
    /// See [`loaded_word_index`].
    #[inline]
    pub(crate) fn from_loaded_slot(address: &Address, slot: &Word) -> Self {
        Self::new(account_key(address), loaded_word_index(slot))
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

    /// Encodes the key as the account, then the word, each big-endian.
    #[inline]
    pub const fn to_be_bytes(self) -> [u8; Self::ENCODED_LEN] {
        let [a, b, c, d] = self.account.to_be_bytes();
        let [e, f, g, h] = self.word.to_be_bytes();
        [a, b, c, d, e, f, g, h]
    }

    /// Decodes a key encoded by [`Self::to_be_bytes`].
    #[inline]
    pub const fn from_be_bytes(bytes: [u8; Self::ENCODED_LEN]) -> Self {
        let [a, b, c, d, e, f, g, h] = bytes;
        Self::new(AccountKey::from_be_bytes([a, b, c, d]), WordIndex::from_be_bytes([e, f, g, h]))
    }
}

impl StorageOverlay {
    /// Returns [`Self::changed_slots`] by word index.
    #[inline]
    pub fn changed_words(&self) -> impl Iterator<Item = (WordIndex, &Tracked<Word>)> {
        self.changed_slots().map(|(slot, value)| (loaded_word_index(slot), value))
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

/// Returns the word index of the slot the interpreter addresses.
///
/// # Errors
/// [`SlotOutOfRange`] when the slot is past the last storage word.
#[inline]
pub fn word_index(slot: &Word) -> Result<WordIndex, SlotOutOfRange> {
    WordIndex::try_from(*slot).map_err(|_| SlotOutOfRange(*slot))
}

/// Returns the slot that names `word`, the inverse of [`word_index`].
#[inline]
pub const fn word_slot(word: WordIndex) -> Word {
    Word::from_limbs([word as u64, 0, 0, 0])
}

/// Reads the word that `slot` of `address` names from `db`.
///
/// # Errors
/// A non-fatal [`DatabaseError`] wrapping [`SlotOutOfRange`] when the slot is past the last storage
/// word: the input addressed storage that cannot exist, which is not an internal failure.
/// Otherwise the database's error.
#[inline]
pub fn read_slot<TDb: DynDatabase + ?Sized>(
    db: &mut TDb,
    address: &Address,
    slot: &Word,
) -> DbResult<Word> {
    let key = StorageKey::from_slot(address, slot).map_err(|err| DatabaseError::new(err, false))?;
    db.get_storage(&key.account(), &key.word())
}

/// Returns the word index of a slot held in the state overlay.
///
/// # Panics
/// When the slot is past the last storage word, which a slot loaded into the overlay never is:
/// every slot enters the overlay through [`read_slot`].
#[inline]
fn loaded_word_index(slot: &Word) -> WordIndex {
    word_index(slot).expect("the state overlay refuses slots past the last storage word")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BaseEvmTypes, Evm, ExecutionError, Precompiles, SpecId,
        bytecode::Bytecode,
        env::BlockEnvExt,
        evm::InMemoryDB,
        interpreter::{Host, MessageExt, MessageKind, op},
        registry::TxRegistry,
    };
    use alloc::vec::Vec;
    use alloy_primitives::{Bytes, address};
    use rstest::rstest;

    const FIRST_PAST_WORD: Word = Word::from_limbs([1 << 32, 0, 0, 0]);

    #[test]
    fn account_key_reads_last_four_bytes_big_endian() {
        let address = address!("0xffffffffffffffffffffffffffffffff01020304");
        assert_eq!(account_key(&address), 0x0102_0304);
    }

    #[rstest]
    #[case(Word::ZERO, Ok(0))]
    #[case(word_slot(WordIndex::MAX), Ok(WordIndex::MAX))]
    #[case(FIRST_PAST_WORD, Err(SlotOutOfRange(FIRST_PAST_WORD)))]
    #[case(Word::MAX, Err(SlotOutOfRange(Word::MAX)))]
    fn word_index_refuses_slots_past_the_last_word(
        #[case] slot: Word,
        #[case] expected: Result<WordIndex, SlotOutOfRange>,
    ) {
        assert_eq!(word_index(&slot), expected);
    }

    #[test]
    fn from_slot_keys_by_account_and_word() {
        let address = Address::with_last_byte(9);
        assert_eq!(StorageKey::from_slot(&address, &Word::from(7)), Ok(StorageKey::new(9, 7)));
        assert_eq!(
            StorageKey::from_slot(&address, &FIRST_PAST_WORD),
            Err(SlotOutOfRange(FIRST_PAST_WORD))
        );
    }

    #[rstest]
    #[case(StorageKey::new(0, 0), [0, 0, 0, 0, 0, 0, 0, 0])]
    #[case(StorageKey::new(0x0102_0304, 0x0506_0708), [1, 2, 3, 4, 5, 6, 7, 8])]
    #[case(StorageKey::new(AccountKey::MAX, WordIndex::MAX), [0xff; StorageKey::ENCODED_LEN])]
    fn encoding_round_trips(
        #[case] key: StorageKey,
        #[case] encoded: [u8; StorageKey::ENCODED_LEN],
    ) {
        assert_eq!(key.to_be_bytes(), encoded);
        assert_eq!(StorageKey::from_be_bytes(encoded), key);
    }

    #[test]
    fn ord_matches_encoded_byte_order() {
        let mut keys = [
            StorageKey::new(1, 0),
            StorageKey::new(0, WordIndex::MAX),
            StorageKey::new(0, 0x100),
            StorageKey::new(0, 1),
            StorageKey::new(0x100, 0),
            StorageKey::new(AccountKey::MAX, 0),
        ];
        let mut encoded: Vec<_> = keys.iter().map(|key| key.to_be_bytes()).collect();
        keys.sort_unstable();
        encoded.sort_unstable();
        assert_eq!(keys.iter().map(|key| key.to_be_bytes()).collect::<Vec<_>>(), encoded);
    }

    #[rstest]
    #[case(&[op::PUSH5, 1, 0, 0, 0, 0, op::SLOAD])]
    #[case(&[op::PUSH1, 1, op::PUSH5, 1, 0, 0, 0, 0, op::SSTORE])]
    fn slot_past_the_last_word_fails_the_message_not_the_node(#[case] code: &'static [u8]) {
        let mut evm = Evm::<BaseEvmTypes>::new(
            SpecId::OSAKA,
            BlockEnvExt::default(),
            TxRegistry::new(),
            InMemoryDB::default(),
            Precompiles::base(SpecId::OSAKA),
        );
        let contract = Address::repeat_byte(0x11);
        let mut message = MessageExt {
            kind: MessageKind::Call,
            destination: contract,
            code_address: contract,
            gas_limit: 50_000,
            code: Bytecode::new_legacy(Bytes::from_static(code)),
            ..MessageExt::default()
        };

        let result = Host::execute_message(&mut evm, &mut message);

        let ExecutionError::Database(error) = result.unwrap_err() else {
            panic!("expected database error")
        };
        assert!(!error.is_fatal());
        assert_eq!(error.downcast_ref(), Some(&SlotOutOfRange(FIRST_PAST_WORD)));
    }
}
