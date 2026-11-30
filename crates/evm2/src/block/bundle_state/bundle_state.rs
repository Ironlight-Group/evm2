use super::{
    AccountRevert, AccountStatus, BlockReverts, BundleAccount, BundleStorage, PlainStateReverts,
    StorageSlot, StorageWithOriginalValues, TransitionState,
    changes::{PlainStorageChangeset, StateChangeset},
    reverts::{AccountInfoRevert, Reverts},
};
use crate::{
    bytecode::Bytecode,
    evm::AccountInfo,
    storage_key::{AccountKey, AccountKeyMap, WordIndex, WordIndexMap},
};
use alloc::{
    collections::{BTreeMap, BTreeSet},
    vec::Vec,
};
use alloy_primitives::{
    Address, B256, KECCAK256_EMPTY, U256,
    map::{AddressMap, AddressSet, B256Map, HashMap, hash_map::Entry},
};
use core::{mem, ops::RangeInclusive};

/// This builder is used to help to facilitate the initialization of `BundleState` struct
#[derive(Debug)]
pub struct BundleBuilder {
    states: AddressSet,
    state_original: AddressMap<AccountInfo>,
    state_present: AddressMap<AccountInfo>,
    state_storage: AccountKeyMap<WordIndexMap<(U256, U256)>>,

    reverts: BTreeSet<(u64, Address)>,
    revert_range: RangeInclusive<u64>,
    revert_account: HashMap<(u64, Address), Option<Option<AccountInfo>>>,
    revert_storage: HashMap<(u64, AccountKey), Vec<(WordIndex, U256)>>,

    contracts: B256Map<Bytecode>,
}

/// Option for [`BundleState`] when converting it to the plain state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OriginalValuesKnown {
    /// Checks changed with original values that [`BundleState`] has.
    ///
    /// If we don't expect parent blocks to be committed or unwinded from database, this option
    /// should be used.
    Yes,
    /// Doesn't check original values, see the implementation of [`BundleState::to_plain_state`]
    /// for more info.
    ///
    /// If the Bundle can be split or extended, we would not be sure about original values, in that
    /// case this option should be used.
    No,
}
impl OriginalValuesKnown {
    /// Original value is not known for sure.
    pub const fn is_not_known(&self) -> bool {
        matches!(self, Self::No)
    }
}

impl Default for BundleBuilder {
    fn default() -> Self {
        BundleBuilder {
            states: AddressSet::default(),
            state_original: AddressMap::default(),
            state_present: AddressMap::default(),
            state_storage: AccountKeyMap::default(),
            reverts: BTreeSet::new(),
            revert_range: 0..=0,
            revert_account: HashMap::default(),
            revert_storage: HashMap::default(),
            contracts: B256Map::default(),
        }
    }
}

impl BundleBuilder {
    /// Creates builder instance.
    ///
    /// `revert_range` indicates the size of BundleState `reverts` field.
    pub fn new(revert_range: RangeInclusive<u64>) -> Self {
        BundleBuilder { revert_range, ..Default::default() }
    }

    /// Applies a transformation to the builder.
    pub fn apply<F>(self, f: F) -> Self
    where
        F: FnOnce(Self) -> Self,
    {
        f(self)
    }

    /// Applies a mutable transformation to the builder.
    pub fn apply_mut<F>(&mut self, f: F) -> &mut Self
    where
        F: FnOnce(&mut Self),
    {
        f(self);
        self
    }

    /// Collects address info of BundleState state.
    pub fn state_address(mut self, address: Address) -> Self {
        self.set_state_address(address);
        self
    }

    /// Collects account info of BundleState state.
    pub fn state_original_account_info(mut self, address: Address, original: AccountInfo) -> Self {
        self.set_state_original_account_info(address, original);
        self
    }

    /// Collects account info of BundleState state.
    pub fn state_present_account_info(mut self, address: Address, present: AccountInfo) -> Self {
        self.set_state_present_account_info(address, present);
        self
    }

    /// Collects storage info of BundleState state.
    pub fn state_storage(
        mut self,
        account: AccountKey,
        storage: WordIndexMap<(U256, U256)>,
    ) -> Self {
        self.set_state_storage(account, storage);
        self
    }

    /// Collects address info of BundleState reverts.
    ///
    /// `block_number` must respect `revert_range`, or the input
    /// will be ignored during the final build process.
    pub fn revert_address(mut self, block_number: u64, address: Address) -> Self {
        self.set_revert_address(block_number, address);
        self
    }

    /// Collects account info of BundleState reverts.
    ///
    /// `block_number` must respect `revert_range`, or the input
    /// will be ignored during the final build process.
    pub fn revert_account_info(
        mut self,
        block_number: u64,
        address: Address,
        account: Option<Option<AccountInfo>>,
    ) -> Self {
        self.set_revert_account_info(block_number, address, account);
        self
    }

    /// Collects storage info of BundleState reverts.
    ///
    /// `block_number` must respect `revert_range`, or the input
    /// will be ignored during the final build process.
    pub fn revert_storage(
        mut self,
        block_number: u64,
        account: AccountKey,
        storage: Vec<(WordIndex, U256)>,
    ) -> Self {
        self.set_revert_storage(block_number, account, storage);
        self
    }

    /// Collects contracts info.
    pub fn contract(mut self, address: B256, bytecode: Bytecode) -> Self {
        self.set_contract(address, bytecode);
        self
    }

    /// Sets address info of BundleState state.
    pub fn set_state_address(&mut self, address: Address) -> &mut Self {
        self.states.insert(address);
        self
    }

    /// Sets original account info of BundleState state.
    pub fn set_state_original_account_info(
        &mut self,
        address: Address,
        original: AccountInfo,
    ) -> &mut Self {
        self.states.insert(address);
        self.state_original.insert(address, original);
        self
    }

    /// Sets present account info of BundleState state.
    pub fn set_state_present_account_info(
        &mut self,
        address: Address,
        present: AccountInfo,
    ) -> &mut Self {
        self.states.insert(address);
        self.state_present.insert(address, present);
        self
    }

    /// Sets storage info of BundleState state.
    pub fn set_state_storage(
        &mut self,
        account: AccountKey,
        storage: WordIndexMap<(U256, U256)>,
    ) -> &mut Self {
        self.state_storage.insert(account, storage);
        self
    }

    /// Sets address info of BundleState reverts.
    pub fn set_revert_address(&mut self, block_number: u64, address: Address) -> &mut Self {
        self.reverts.insert((block_number, address));
        self
    }

    /// Sets account info of BundleState reverts.
    pub fn set_revert_account_info(
        &mut self,
        block_number: u64,
        address: Address,
        account: Option<Option<AccountInfo>>,
    ) -> &mut Self {
        self.reverts.insert((block_number, address));
        self.revert_account.insert((block_number, address), account);
        self
    }

    /// Sets storage info of BundleState reverts.
    pub fn set_revert_storage(
        &mut self,
        block_number: u64,
        account: AccountKey,
        storage: Vec<(WordIndex, U256)>,
    ) -> &mut Self {
        self.revert_storage.insert((block_number, account), storage);
        self
    }

    /// Sets contracts info.
    pub fn set_contract(&mut self, address: B256, bytecode: Bytecode) -> &mut Self {
        self.contracts.insert(address, bytecode);
        self
    }

    /// Creates `BundleState` instance based on collected information.
    pub fn build(mut self) -> BundleState {
        let state = self
            .states
            .into_iter()
            .map(|address| {
                let bundle_account = BundleAccount::new(
                    self.state_original.remove(&address),
                    self.state_present.remove(&address),
                    AccountStatus::Changed,
                );
                (address, bundle_account)
            })
            .collect::<AddressMap<_>>();
        let storage = self
            .state_storage
            .into_iter()
            .map(|(account, words)| (account, changed_words(words)))
            .collect::<BundleStorage>();

        let mut reverts_map = BTreeMap::new();
        for block_number in self.revert_range {
            reverts_map.insert(block_number, BlockReverts::default());
        }
        self.reverts.into_iter().for_each(|(block_number, address)| {
            let account =
                match self.revert_account.remove(&(block_number, address)).unwrap_or_default() {
                    Some(Some(account)) => AccountInfoRevert::RevertTo(account),
                    Some(None) => AccountInfoRevert::DeleteIt,
                    None => AccountInfoRevert::DoNothing,
                };
            let account_revert = AccountRevert { account, previous_status: AccountStatus::Changed };
            if let Some(block) = reverts_map.get_mut(&block_number) {
                block.accounts.push((address, account_revert));
            }
        });
        for ((block_number, account), words) in self.revert_storage {
            if let Some(block) = reverts_map.get_mut(&block_number) {
                block.storage.entry(account).or_default().extend(words);
            }
        }

        let reverts = Reverts::new(reverts_map.into_values().collect());
        BundleState {
            state_size: state.len() + storage_len(&storage),
            reverts_size: reverts.iter().map(BlockReverts::size_hint).sum(),
            state,
            storage,
            contracts: self.contracts,
            reverts,
        }
    }

    /// Getter for `states` field
    pub const fn get_states(&self) -> &AddressSet {
        &self.states
    }

    /// Mutable getter for `states` field
    pub const fn get_states_mut(&mut self) -> &mut AddressSet {
        &mut self.states
    }

    /// Mutable getter for `state_original` field
    pub const fn get_state_original_mut(&mut self) -> &mut AddressMap<AccountInfo> {
        &mut self.state_original
    }

    /// Mutable getter for `state_present` field
    pub const fn get_state_present_mut(&mut self) -> &mut AddressMap<AccountInfo> {
        &mut self.state_present
    }

    /// Mutable getter for `state_storage` field
    pub const fn get_state_storage_mut(
        &mut self,
    ) -> &mut AccountKeyMap<WordIndexMap<(U256, U256)>> {
        &mut self.state_storage
    }

    /// Mutable getter for `reverts` field
    pub const fn get_reverts_mut(&mut self) -> &mut BTreeSet<(u64, Address)> {
        &mut self.reverts
    }

    /// Mutable getter for `revert_range` field
    pub const fn get_revert_range_mut(&mut self) -> &mut RangeInclusive<u64> {
        &mut self.revert_range
    }

    /// Mutable getter for `revert_account` field
    pub const fn get_revert_account_mut(
        &mut self,
    ) -> &mut HashMap<(u64, Address), Option<Option<AccountInfo>>> {
        &mut self.revert_account
    }

    /// Mutable getter for `revert_storage` field
    pub const fn get_revert_storage_mut(
        &mut self,
    ) -> &mut HashMap<(u64, AccountKey), Vec<(WordIndex, U256)>> {
        &mut self.revert_storage
    }

    /// Mutable getter for `contracts` field
    pub const fn get_contracts_mut(&mut self) -> &mut B256Map<Bytecode> {
        &mut self.contracts
    }
}

/// Bundle retention policy for applying substate to the bundle.
#[derive(Debug)]
pub enum BundleRetention {
    /// Only plain state is updated.
    PlainState,
    /// Both, plain state and reverts, are retained
    Reverts,
}

impl BundleRetention {
    /// Returns `true` if reverts should be retained.
    pub const fn includes_reverts(&self) -> bool {
        matches!(self, Self::Reverts)
    }
}

/// Bundle state contain only values that got changed
///
/// For every account and storage word it contains both original and present state.
///
/// This is needed to decide if there were any changes to the account.
///
/// Changes are applied and reverts are created when TransitionState is applied to BundleState.
///
/// And can be used to revert BundleState to the state before transition.
#[derive(Default, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct BundleState {
    /// Account state
    pub state: AddressMap<BundleAccount>,
    /// Storage of every account, keyed by account, then word.
    ///
    /// Storage carries no status. Destroying or creating an account leaves its words as they
    /// are, so a word absent from this map is read from the database.
    pub storage: BundleStorage,
    /// All created contracts in this block.
    pub contracts: B256Map<Bytecode>,
    /// Changes to revert
    ///
    /// **Note**: Inside vector is *not* sorted by address.
    ///
    /// But it is unique by address.
    pub reverts: Reverts,
    /// The size of the plain state in the bundle state
    pub state_size: usize,
    /// The size of reverts in the bundle state
    pub reverts_size: usize,
}

impl BundleState {
    /// Returns builder instance for further manipulation.
    pub fn builder(revert_range: RangeInclusive<u64>) -> BundleBuilder {
        BundleBuilder::new(revert_range)
    }

    /// Creates it with new and old values of both Storage and AccountInfo.
    ///
    /// Each block of `reverts` is its account reverts and its storage reverts.
    pub fn new(
        state: impl IntoIterator<Item = (Address, Option<AccountInfo>, Option<AccountInfo>)>,
        storage: impl IntoIterator<
            Item = (AccountKey, impl IntoIterator<Item = (WordIndex, (U256, U256))>),
        >,
        reverts: impl IntoIterator<
            Item = (
                impl IntoIterator<Item = (Address, Option<Option<AccountInfo>>)>,
                impl IntoIterator<Item = (AccountKey, impl IntoIterator<Item = (WordIndex, U256)>)>,
            ),
        >,
        contracts: impl IntoIterator<Item = (B256, Bytecode)>,
    ) -> Self {
        let state = state
            .into_iter()
            .map(|(address, original, present)| {
                (address, BundleAccount::new(original, present, AccountStatus::Changed))
            })
            .collect::<AddressMap<_>>();
        let storage = storage
            .into_iter()
            .map(|(account, words)| (account, changed_words(words)))
            .collect::<BundleStorage>();

        let reverts = reverts
            .into_iter()
            .map(|(accounts, storage)| BlockReverts {
                accounts: accounts
                    .into_iter()
                    .map(|(address, account)| {
                        let account = match account {
                            Some(Some(account)) => AccountInfoRevert::RevertTo(account),
                            Some(None) => AccountInfoRevert::DeleteIt,
                            None => AccountInfoRevert::DoNothing,
                        };
                        (
                            address,
                            AccountRevert { account, previous_status: AccountStatus::Changed },
                        )
                    })
                    .collect(),
                storage: storage
                    .into_iter()
                    .map(|(account, words)| (account, words.into_iter().collect()))
                    .collect(),
            })
            .collect::<Vec<_>>();

        Self {
            state_size: state.len() + storage_len(&storage),
            reverts_size: reverts.iter().map(BlockReverts::size_hint).sum(),
            state,
            storage,
            contracts: contracts.into_iter().collect(),
            reverts: Reverts::new(reverts),
        }
    }

    /// Returns the approximate size of changes in the bundle state.
    ///
    /// The estimation is not precise, because the information about the number of
    /// destroyed entries that need to be removed is not accessible to the bundle state.
    pub fn size_hint(&self) -> usize {
        self.state_size + self.reverts_size + self.contracts.len()
    }

    /// Returns reference to the state.
    pub const fn state(&self) -> &AddressMap<BundleAccount> {
        &self.state
    }

    /// Checks whether bundle state changes no account and no storage.
    pub fn is_empty(&self) -> bool {
        self.state.is_empty() && self.storage.is_empty()
    }

    /// Return number of changed accounts.
    pub fn len(&self) -> usize {
        self.state.len()
    }

    /// Gets account from state.
    pub fn account(&self, address: &Address) -> Option<&BundleAccount> {
        self.state.get(address)
    }

    /// Gets bytecode from state.
    pub fn bytecode(&self, hash: &B256) -> Option<Bytecode> {
        self.contracts.get(hash).cloned()
    }

    /// Gets storage value from state.
    ///
    /// Returns `None` if the bundle does not hold the word, whatever the status of its account.
    /// The caller then reads the database.
    pub fn storage(&self, account: &AccountKey, word: &WordIndex) -> Option<U256> {
        self.storage.get(account)?.get(word).map(StorageSlot::present_value)
    }

    /// Consumes [`TransitionState`] by applying the changes and creating the
    /// reverts.
    ///
    /// If [`BundleRetention::includes_reverts`] is `true`, then the reverts will
    /// be retained.
    pub fn apply_transitions_and_create_reverts(
        &mut self,
        transitions: TransitionState,
        retention: BundleRetention,
    ) {
        let include_reverts = retention.includes_reverts();
        let TransitionState { transitions, storage } = transitions;
        // Pessimistically pre-allocate assuming _all_ accounts changed.
        let mut reverts = BlockReverts::default();
        if include_reverts {
            reverts.accounts.reserve(transitions.len());
        }

        self.state.reserve(transitions.len());
        for (address, transition) in transitions {
            // Add new contract if it was created/changed.
            if let Some((hash, new_bytecode)) = transition.has_new_contract() {
                self.contracts.insert(hash, new_bytecode.clone());
            }
            // Update state and create revert.
            let revert = match self.state.entry(address) {
                Entry::Occupied(mut entry) => entry.get_mut().update_and_create_revert(transition),
                Entry::Vacant(entry) => {
                    // Make revert from transition account
                    let present_bundle = transition.present_bundle_account();
                    let revert = transition.create_revert();
                    if revert.is_some() {
                        self.state_size += 1;
                        entry.insert(present_bundle);
                    }
                    revert
                }
            };

            // Append revert if present.
            if let Some(revert) = revert.filter(|_| include_reverts) {
                reverts.accounts.push((address, revert));
            }
        }

        for (account, words) in storage {
            let present = self.storage.entry(account).or_default();
            present.reserve(words.len());
            let mut previous = WordIndexMap::default();
            for (word, slot) in words {
                if include_reverts && slot.is_changed() {
                    previous.insert(word, slot.original_value());
                }
                // Keeps the original value the bundle already has.
                match present.entry(word) {
                    Entry::Occupied(mut entry) => {
                        entry.get_mut().present_value = slot.present_value()
                    }
                    Entry::Vacant(entry) => {
                        self.state_size += 1;
                        entry.insert(slot);
                    }
                }
            }
            if present.is_empty() {
                self.storage.remove(&account);
            }
            if !previous.is_empty() {
                reverts.storage.insert(account, previous);
            }
        }

        self.reverts_size += reverts.size_hint();
        self.reverts.push(reverts);
    }

    /// Generate a [`StateChangeset`] from the bundle state without consuming
    /// it.
    pub fn to_plain_state(&self, is_value_known: OriginalValuesKnown) -> StateChangeset {
        // Pessimistically pre-allocate assuming _all_ accounts changed.
        let mut accounts = Vec::with_capacity(self.state.len());
        let mut storage = Vec::with_capacity(self.storage.len());

        for (address, account) in &self.state {
            // Append account info if it is changed.
            if is_value_known.is_not_known() || account.is_info_changed() {
                let info =
                    account.info.as_ref().map(|info| AccountInfo { code: None, ..info.clone() });
                accounts.push((*address, info));
            }
        }

        // Storage has no status, so a destroyed account emits its changed words like any other.
        for (account, words) in &self.storage {
            let changed = words
                .iter()
                .filter(|(_, slot)| is_value_known.is_not_known() || slot.is_changed())
                .map(|(word, slot)| (*word, slot.present_value()))
                .collect::<Vec<_>>();
            if !changed.is_empty() {
                storage.push(PlainStorageChangeset { account: *account, storage: changed });
            }
        }

        let contracts = self
            .contracts
            .iter()
            // Remove empty bytecodes
            .filter(|(b, _)| **b != KECCAK256_EMPTY)
            .map(|(b, code)| (*b, code.clone()))
            .collect::<Vec<_>>();
        StateChangeset { accounts, storage, contracts }
    }

    /// Generates a [`StateChangeset`] and [`PlainStateReverts`] from the bundle
    /// state.
    pub fn to_plain_state_and_reverts(
        &self,
        is_value_known: OriginalValuesKnown,
    ) -> (StateChangeset, PlainStateReverts) {
        (self.to_plain_state(is_value_known), self.reverts.to_plain_state_reverts())
    }

    /// Consumes the bundle state and split it into a [`StateChangeset`] and a
    /// [`PlainStateReverts`].
    #[deprecated = "Use `to_plain_state_and_reverts` instead"]
    pub fn into_plain_state_and_reverts(
        self,
        is_value_known: OriginalValuesKnown,
    ) -> (StateChangeset, PlainStateReverts) {
        self.to_plain_state_and_reverts(is_value_known)
    }

    /// Extends the accounts of the bundle with other accounts.
    pub fn extend_state(&mut self, other_state: AddressMap<BundleAccount>) {
        self.state.reserve(other_state.len());
        for (address, other_account) in other_state {
            match self.state.entry(address) {
                Entry::Occupied(mut entry) => {
                    let this = entry.get_mut();
                    this.info = other_account.info;
                    this.status.transition(other_account.status);
                }
                Entry::Vacant(entry) => {
                    // Just insert if empty
                    self.state_size += 1;
                    entry.insert(other_account);
                }
            }
        }
    }

    /// Extends the storage of the bundle with other storage, keeping the original values this
    /// bundle already has.
    pub fn extend_storage(&mut self, other_storage: BundleStorage) {
        self.storage.reserve(other_storage.len());
        for (account, other_words) in other_storage {
            let words = self.storage.entry(account).or_default();
            words.reserve(other_words.len());
            for (word, slot) in other_words {
                match words.entry(word) {
                    Entry::Occupied(mut entry) => {
                        entry.get_mut().present_value = slot.present_value()
                    }
                    Entry::Vacant(entry) => {
                        self.state_size += 1;
                        entry.insert(slot);
                    }
                }
            }
        }
    }

    /// Extends the state with state that is build on top of it.
    pub fn extend(&mut self, mut other: Self) {
        let mut seen = AddressSet::default();
        for (address, revert) in other.reverts.iter_mut().flat_map(|block| &mut block.accounts) {
            // `other` was built on a fresh bundle, so its first revert for an account records the
            // account as freshly loaded. Revert to the status this bundle accumulated instead.
            // Later reverts record statuses local to `other`, so they combine with it.
            if let Some(this_account) = self.state.get(address) {
                if seen.insert(*address) {
                    revert.previous_status = this_account.status;
                } else {
                    let mut status = this_account.status;
                    status.transition(revert.previous_status);
                    revert.previous_status = status;
                }
            }
        }
        self.reverts_size += other.reverts.iter().map(BlockReverts::size_hint).sum::<usize>();
        // Extension of state
        self.extend_state(other.state);
        self.extend_storage(other.storage);
        // Contract can be just extended, when counter is introduced we will take into account that.
        self.contracts.extend(other.contracts);
        // Reverts can be just extended
        self.reverts.extend(other.reverts);
    }

    /// Takes first N raw reverts from the [`BundleState`].
    pub fn take_n_reverts(&mut self, reverts_to_take: usize) -> Reverts {
        // Split is done as [0, num) and [num, len].
        if reverts_to_take > self.reverts.len() {
            return self.take_all_reverts();
        }
        let this = self.reverts.split_off(reverts_to_take);
        self.reverts_size = this.iter().map(BlockReverts::size_hint).sum();
        mem::replace(&mut self.reverts, Reverts::new(this))
    }

    /// Returns and clears all reverts from [`BundleState`].
    pub fn take_all_reverts(&mut self) -> Reverts {
        self.reverts_size = 0;
        mem::take(&mut self.reverts)
    }

    /// Reverts the state changes of the latest transition.
    ///
    /// **Note**: This is the same as `BundleState::revert(1)`
    ///
    /// Returns true if the state was reverted.
    pub fn revert_latest(&mut self) -> bool {
        // Revert the latest recorded state
        let Some(reverts) = self.reverts.pop() else { return false };
        self.reverts_size -= reverts.size_hint();
        for (address, revert_account) in reverts.accounts {
            match self.state.entry(address) {
                Entry::Occupied(mut entry) => {
                    if entry.get_mut().revert(revert_account) {
                        self.state_size -= 1;
                        entry.remove();
                    }
                }
                Entry::Vacant(entry) => {
                    // Create empty account that we will revert on.
                    // Only place where this account is not existing is if revert is DeleteIt.
                    let mut account =
                        BundleAccount::new(None, None, AccountStatus::LoadedNotExisting);
                    if !account.revert(revert_account) {
                        self.state_size += 1;
                        entry.insert(account);
                    }
                }
            }
        }
        for (account, previous) in reverts.storage {
            let words = self.storage.entry(account).or_default();
            for (word, value) in previous {
                // Don't overwrite original values if present
                // if storage is not present set original value as current value.
                match words.entry(word) {
                    Entry::Occupied(mut entry) => entry.get_mut().present_value = value,
                    Entry::Vacant(entry) => {
                        self.state_size += 1;
                        entry.insert(StorageSlot::new(value));
                    }
                }
            }
        }
        true
    }

    /// Reverts the state changes by N transitions back.
    ///
    /// See also [`Self::revert_latest`]
    pub fn revert(&mut self, mut num_transitions: usize) {
        if num_transitions == 0 {
            return;
        }

        while self.revert_latest() {
            num_transitions -= 1;
            if num_transitions == 0 {
                // Break the loop.
                break;
            }
        }
    }

    /// Prepends present the state with the given [`BundleState`].
    ///
    /// It adds changes from the given state but does not override any existing changes.
    ///
    /// The given state's reverts are discarded; this bundle keeps its own.
    pub fn prepend_state(&mut self, mut other: BundleState) {
        let other_reverts = other.reverts.len();
        // Take this bundle
        let this_bundle = mem::take(self);
        // Extend other bundle with this
        other.extend(this_bundle);
        // Discard other's reverts, which come first
        other.take_n_reverts(other_reverts);
        // Swap bundles
        mem::swap(self, &mut other)
    }
}

fn changed_words(
    words: impl IntoIterator<Item = (WordIndex, (U256, U256))>,
) -> StorageWithOriginalValues {
    words
        .into_iter()
        .map(|(word, (original, present))| (word, StorageSlot::new_changed(original, present)))
        .collect()
}

fn storage_len(storage: &BundleStorage) -> usize {
    storage.values().map(StorageWithOriginalValues::len).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        block::bundle_state::{PlainStorageRevert, TransitionAccount},
        storage_key::account_key,
    };
    use alloc::vec;

    #[test]
    fn transition_states() {
        // Dummy data
        let address = Address::repeat_byte(0x01);
        let acc1 = AccountInfo { balance: U256::from(10), nonce: 1, ..Default::default() };

        let mut bundle_state = BundleState::default();

        // Have transition from loaded to all other states

        let transition =
            TransitionAccount { info: Some(acc1), ..TransitionAccount::new_empty_eip161() };

        // Apply first transition
        bundle_state.apply_transitions_and_create_reverts(
            TransitionState::single(address, transition.clone()),
            BundleRetention::Reverts,
        );
    }

    const fn account1() -> Address {
        Address::repeat_byte(0x60)
    }

    const fn account2() -> Address {
        Address::repeat_byte(0x61)
    }

    const fn storage1() -> AccountKey {
        account_key(&account1())
    }

    const fn slot1() -> WordIndex {
        5
    }

    const fn slot2() -> WordIndex {
        7
    }

    /// Tests bundle one.
    fn test_bundle1() -> BundleState {
        // Block changes
        BundleState::new(
            vec![
                (
                    account1(),
                    None,
                    Some(AccountInfo { nonce: 1, balance: U256::from(10), ..Default::default() }),
                ),
                (
                    account2(),
                    None,
                    Some(AccountInfo { nonce: 1, balance: U256::from(10), ..Default::default() }),
                ),
            ],
            vec![(
                storage1(),
                vec![
                    (slot1(), (U256::ZERO, U256::from(10))),
                    (slot2(), (U256::ZERO, U256::from(15))),
                ],
            )],
            vec![(
                vec![(account1(), Some(None)), (account2(), Some(None))],
                vec![(storage1(), vec![(slot1(), U256::ZERO), (slot2(), U256::ZERO)])],
            )],
            vec![],
        )
    }

    /// Tests bundle two.
    fn test_bundle2() -> BundleState {
        // Block changes
        BundleState::new(
            vec![(
                account1(),
                None,
                Some(AccountInfo { nonce: 3, balance: U256::from(20), ..Default::default() }),
            )],
            vec![(storage1(), vec![(slot1(), (U256::ZERO, U256::from(15)))])],
            vec![(
                vec![(
                    account1(),
                    Some(Some(AccountInfo {
                        nonce: 1,
                        balance: U256::from(10),
                        ..Default::default()
                    })),
                )],
                vec![(storage1(), vec![(slot1(), U256::from(10))])],
            )],
            vec![],
        )
    }

    /// Tests bundle three.
    fn test_bundle3() -> BundleState {
        BundleState::builder(0..=0)
            .state_present_account_info(
                account1(),
                AccountInfo { nonce: 1, balance: U256::from(10), ..Default::default() },
            )
            .state_storage(
                storage1(),
                HashMap::from_iter([(slot1(), (U256::ZERO, U256::from(10)))]),
            )
            .state_address(account2())
            .state_present_account_info(
                account2(),
                AccountInfo { nonce: 1, balance: U256::from(10), ..Default::default() },
            )
            .revert_address(0, account1())
            .revert_account_info(0, account1(), Some(None))
            .revert_storage(0, storage1(), vec![(slot1(), U256::ZERO)])
            .revert_account_info(0, account2(), Some(None))
            .build()
    }

    /// Tests bundle four.
    fn test_bundle4() -> BundleState {
        BundleState::builder(0..=0)
            .state_present_account_info(
                account1(),
                AccountInfo { nonce: 3, balance: U256::from(20), ..Default::default() },
            )
            .state_storage(
                storage1(),
                HashMap::from_iter([(slot1(), (U256::ZERO, U256::from(15)))]),
            )
            .revert_address(0, account1())
            .revert_account_info(
                0,
                account1(),
                Some(Some(AccountInfo { nonce: 1, balance: U256::from(10), ..Default::default() })),
            )
            .revert_storage(0, storage1(), vec![(slot1(), U256::from(10))])
            .build()
    }

    /// Per-block bundles are built on a fresh bundle, so merging them must still revert an account
    /// to the status accumulated over the earlier blocks.
    #[test]
    fn extend_reverts_to_accumulated_status() {
        let address = Address::repeat_byte(0x70);
        let info = AccountInfo { nonce: 1, balance: U256::from(10), ..Default::default() };
        let destroy = TransitionAccount {
            info: None,
            status: AccountStatus::Destroyed,
            previous_info: Some(info.clone()),
            previous_status: AccountStatus::Loaded,
        };
        let destroy_storage = (slot1(), StorageSlot::new_changed(U256::from(3), U256::ZERO));
        let recreate =
            TransitionAccount { info: Some(info), ..TransitionAccount::new_empty_eip161() };
        let recreate_storage = (slot2(), StorageSlot::new_changed(U256::ZERO, U256::from(5)));
        let transitions = |transition, word| TransitionState {
            storage: BundleStorage::from_iter([(
                account_key(&address),
                HashMap::from_iter([word]),
            )]),
            ..TransitionState::single(address, transition)
        };
        let block_bundle = |transition, word| {
            let mut bundle = BundleState::default();
            bundle.apply_transitions_and_create_reverts(
                transitions(transition, word),
                BundleRetention::Reverts,
            );
            bundle
        };

        let first = block_bundle(destroy, destroy_storage);
        let mut merged = first.clone();
        merged.extend(block_bundle(recreate.clone(), recreate_storage));

        // A single bundle built over both blocks tracks the status across them.
        let mut cumulative = first.clone();
        cumulative.apply_transitions_and_create_reverts(
            transitions(
                TransitionAccount {
                    status: AccountStatus::DestroyedChanged,
                    previous_status: AccountStatus::Destroyed,
                    ..recreate
                },
                recreate_storage,
            ),
            BundleRetention::Reverts,
        );
        assert_eq!(merged.state[&address].status, AccountStatus::DestroyedChanged);
        // The destroyed account's word and the recreated account's word are both still there.
        assert_eq!(merged.storage(&account_key(&address), &slot1()), Some(U256::ZERO));
        assert_eq!(merged.storage(&account_key(&address), &slot2()), Some(U256::from(5)));
        assert_eq!(merged.reverts, cumulative.reverts);

        merged.revert(1);
        cumulative.revert(1);
        let account = &merged.state[&address];
        assert_eq!(account.status, AccountStatus::Destroyed);
        assert!(account.was_destroyed());
        assert_eq!(merged, cumulative);
    }

    /// Every block of an extending bundle reverts to the status accumulated over the earlier
    /// blocks, not only the first one.
    #[test]
    fn extend_reverts_later_blocks_to_accumulated_status() {
        let address = Address::repeat_byte(0x71);
        let info = AccountInfo { nonce: 1, balance: U256::from(10), ..Default::default() };
        let changed = AccountInfo { balance: U256::from(11), ..info.clone() };
        let transition = |previous: &AccountInfo, next: &AccountInfo, from, to| TransitionAccount {
            info: Some(next.clone()),
            status: to,
            previous_info: Some(previous.clone()),
            previous_status: from,
        };
        let block_bundle = |transitions: &[TransitionAccount]| {
            let mut bundle = BundleState::default();
            for transition in transitions {
                bundle.apply_transitions_and_create_reverts(
                    TransitionState::single(address, transition.clone()),
                    BundleRetention::Reverts,
                );
            }
            bundle
        };
        let destroy = TransitionAccount {
            info: None,
            previous_info: Some(info.clone()),
            ..transition(&info, &info, AccountStatus::Loaded, AccountStatus::Destroyed)
        };
        let recreate = TransitionAccount {
            previous_info: None,
            ..transition(
                &info,
                &info,
                AccountStatus::LoadedNotExisting,
                AccountStatus::InMemoryChange,
            )
        };
        let change = transition(
            &info,
            &changed,
            AccountStatus::InMemoryChange,
            AccountStatus::InMemoryChange,
        );

        let mut merged = block_bundle(core::slice::from_ref(&destroy));
        merged.extend(block_bundle(&[recreate.clone(), change.clone()]));

        // A single bundle built over every block tracks the status across them.
        let mut cumulative = block_bundle(&[destroy]);
        for (previous, transition) in
            [(AccountStatus::Destroyed, recreate), (AccountStatus::DestroyedChanged, change)]
        {
            cumulative.apply_transitions_and_create_reverts(
                TransitionState::single(
                    address,
                    TransitionAccount {
                        status: AccountStatus::DestroyedChanged,
                        previous_status: previous,
                        ..transition
                    },
                ),
                BundleRetention::Reverts,
            );
        }
        assert_eq!(merged.reverts, cumulative.reverts);

        merged.revert(1);
        cumulative.revert(1);
        assert_eq!(merged.state[&address].status, AccountStatus::DestroyedChanged);
        assert_eq!(merged, cumulative);
    }

    fn sanity_path(bundle1: BundleState, bundle2: BundleState) {
        let mut extended = bundle1.clone();
        extended.extend(bundle2.clone());

        let mut reverted = extended.clone();
        // Revert zero does nothing.
        reverted.revert(0);
        assert_eq!(reverted, extended);

        // Revert by one gives us bundle one.
        reverted.revert(1);
        assert_eq!(reverted, bundle1);

        // Reverted by additional one leaves no account, no revert and no changed word.
        reverted.revert(1);
        assert_reverted_to_nothing(&reverted);

        let mut reverted = extended.clone();

        // Reverted by bigger number gives the same.
        reverted.revert(10);
        assert_reverted_to_nothing(&reverted);
    }

    /// A reverted word stays in the bundle with its original value, because storage has no
    /// status that could say the word is gone.
    fn assert_reverted_to_nothing(bundle: &BundleState) {
        assert!(bundle.state.is_empty());
        assert!(bundle.reverts.is_empty());
        assert_eq!(bundle.reverts_size, 0);
        assert!(bundle.storage.values().flatten().all(|(_, slot)| !slot.is_changed()));
        assert!(bundle.to_plain_state(OriginalValuesKnown::Yes).storage.is_empty());
    }

    #[test]
    fn extend_on_destroyed_values() {
        let base_bundle1 = test_bundle1();
        let base_bundle2 = test_bundle2();

        // test1
        // bundle1 has Destroyed
        // bundle2 has Changed
        // end should be DestroyedChanged.
        let mut b1 = base_bundle1.clone();
        let mut b2 = base_bundle2.clone();
        b1.state.get_mut(&account1()).unwrap().status = AccountStatus::Destroyed;
        b2.state.get_mut(&account1()).unwrap().status = AccountStatus::Changed;
        b1.extend(b2);
        assert_eq!(b1.state.get_mut(&account1()).unwrap().status, AccountStatus::DestroyedChanged);

        // test2
        // bundle1 has Changed
        // bundle2 has Destroyed
        // end should be Destroyed
        let mut b1 = base_bundle1.clone();
        let mut b2 = base_bundle2.clone();
        b1.state.get_mut(&account1()).unwrap().status = AccountStatus::Changed;
        b2.state.get_mut(&account1()).unwrap().status = AccountStatus::Destroyed;
        b1.extend(b2);
        assert_eq!(b1.state.get_mut(&account1()).unwrap().status, AccountStatus::Destroyed);

        // test2 extension
        // The destroyed account keeps the words of b1, and the revert of b2 is as b2 made it.
        assert_eq!(b1.storage(&storage1(), &slot1()), Some(U256::from(15)));
        assert_eq!(b1.storage(&storage1(), &slot2()), Some(U256::from(15)));
        assert_eq!(b1.reverts[0], base_bundle1.reverts[0]);
        assert_eq!(b1.reverts[1].storage, base_bundle2.reverts[0].storage);

        // test3
        // bundle1 has InMemoryChange
        // bundle2 has Change
        // end should be InMemoryChange.

        let mut b1 = base_bundle1.clone();
        let mut b2 = base_bundle2.clone();
        b1.state.get_mut(&account1()).unwrap().status = AccountStatus::InMemoryChange;
        b2.state.get_mut(&account1()).unwrap().status = AccountStatus::Changed;
        b1.extend(b2);
        assert_eq!(b1.state.get_mut(&account1()).unwrap().status, AccountStatus::InMemoryChange);
    }

    #[test]
    fn destroyed_account_emits_its_changed_words_and_no_wipe() {
        let mut bundle = test_bundle1();
        let account = bundle.state.get_mut(&account1()).unwrap();
        account.status = AccountStatus::Destroyed;
        account.info = None;
        bundle.storage.get_mut(&storage1()).unwrap().insert(slot2(), StorageSlot::new(U256::ONE));

        let changeset = bundle.to_plain_state(OriginalValuesKnown::Yes);
        assert_eq!(
            changeset.storage,
            [PlainStorageChangeset {
                account: storage1(),
                storage: vec![(slot1(), U256::from(10))]
            }]
        );
        assert_eq!(
            bundle.reverts.to_plain_state_reverts().storage[0],
            [PlainStorageRevert {
                account: storage1(),
                storage_revert: bundle.reverts[0].storage[&storage1()]
                    .iter()
                    .map(|(word, value)| (*word, *value))
                    .collect(),
            }]
        );
    }

    #[test]
    fn storage_read_ignores_account_status() {
        let unwritten = 9;
        for status in [
            AccountStatus::LoadedNotExisting,
            AccountStatus::InMemoryChange,
            AccountStatus::Destroyed,
            AccountStatus::DestroyedChanged,
            AccountStatus::DestroyedAgain,
        ] {
            let mut bundle = test_bundle1();
            bundle.state.get_mut(&account1()).unwrap().status = status;
            assert_eq!(bundle.storage(&storage1(), &slot1()), Some(U256::from(10)));
            assert_eq!(bundle.storage(&storage1(), &unwritten), None, "{status:?}");
        }
    }

    #[test]
    fn storage_of_an_account_without_info_change_is_applied_and_reverted() {
        let word = StorageSlot::new_changed(U256::from(7), U256::from(8));
        let mut bundle = BundleState::default();
        bundle.apply_transitions_and_create_reverts(
            TransitionState {
                storage: BundleStorage::from_iter([(
                    storage1(),
                    HashMap::from_iter([(slot1(), word)]),
                )]),
                ..Default::default()
            },
            BundleRetention::Reverts,
        );
        assert!(bundle.state.is_empty());
        assert!(!bundle.is_empty());
        assert_eq!(bundle.storage(&storage1(), &slot1()), Some(U256::from(8)));
        assert_eq!(bundle.reverts[0].storage[&storage1()][&slot1()], U256::from(7));
        assert_eq!(bundle.size_hint(), 2);

        assert!(bundle.revert_latest());
        assert_eq!(bundle.storage(&storage1(), &slot1()), Some(U256::from(7)));
    }

    #[test]
    fn test_sanity_path() {
        sanity_path(test_bundle1(), test_bundle2());
        sanity_path(test_bundle3(), test_bundle4());
    }

    #[test]
    fn test_multi_reverts_with_delete() {
        let mut state = BundleState::builder(0..=3)
            .revert_address(0, account1())
            .revert_account_info(2, account1(), Some(Some(AccountInfo::default())))
            .revert_account_info(3, account1(), Some(None))
            .build();

        state.revert_latest();
        // State for account one was deleted
        assert_eq!(state.account(&account1()), None);

        state.revert_latest();
        // State is set to
        assert_eq!(
            state.account(&account1()),
            Some(&BundleAccount::new(None, Some(AccountInfo::default()), AccountStatus::Changed))
        );
    }

    #[test]
    fn test_revert_capacity() {
        let state = BundleState::builder(0..=3)
            .revert_address(0, account1())
            .revert_address(2, account2())
            .revert_account_info(0, account1(), Some(None))
            .revert_account_info(2, account2(), None)
            .revert_storage(0, storage1(), vec![(slot1(), U256::from(10))])
            .build();

        assert_eq!(state.reverts.len(), 4);
        assert_eq!(state.reverts[1], BlockReverts::default());
        assert_eq!(state.reverts[3], BlockReverts::default());
        assert_eq!(state.reverts[0].accounts.len(), 1);
        assert_eq!(state.reverts[2].accounts.len(), 1);
        assert_eq!(state.reverts[0].storage[&storage1()][&slot1()], U256::from(10));

        let (addr1, revert1) = &state.reverts[0].accounts[0];
        assert_eq!(addr1, &account1());
        assert_eq!(revert1.account, AccountInfoRevert::DeleteIt);

        let (addr2, revert2) = &state.reverts[2].accounts[0];
        assert_eq!(addr2, &account2());
        assert_eq!(revert2.account, AccountInfoRevert::DoNothing);
    }

    #[test]
    fn take_reverts() {
        let bundle1 = test_bundle1();
        let bundle2 = test_bundle2();

        let mut extended = bundle1.clone();
        extended.extend(bundle2.clone());

        // Check that we have two reverts
        assert_eq!(extended.reverts.len(), 2);

        // Take all by big N
        let mut extended2 = extended.clone();
        assert_eq!(extended2.take_n_reverts(100), extended.reverts);

        // Take all reverts
        let mut extended2 = extended.clone();
        assert_eq!(extended2.take_all_reverts(), extended.reverts);

        // Take zero revert
        let taken_reverts = extended.take_n_reverts(0);
        assert_eq!(taken_reverts, Reverts::default());
        assert_eq!(extended.reverts.len(), 2);

        // Take one revert
        let taken_reverts = extended.take_n_reverts(1);
        assert_eq!(taken_reverts, bundle1.reverts);

        // Take last revert
        let taken_reverts = extended.take_n_reverts(1);
        assert_eq!(taken_reverts, bundle2.reverts);
    }

    #[test]
    fn prepend_state() {
        let address1 = account1();
        let address2 = account2();

        let account1 = AccountInfo { nonce: 1, ..Default::default() };
        let account1_changed = AccountInfo { nonce: 1, ..Default::default() };
        let account2 = AccountInfo { nonce: 1, ..Default::default() };

        let present_state = BundleState::builder(2..=2)
            .state_present_account_info(address1, account1_changed.clone())
            .revert_account_info(2, address1, Some(None))
            .build();
        assert_eq!(present_state.reverts.len(), 1);
        let present_reverts = present_state.reverts.clone();
        let previous_state = BundleState::builder(1..=1)
            .state_present_account_info(address1, account1)
            .state_present_account_info(address2, account2.clone())
            .revert_account_info(1, address2, Some(None))
            .build();
        assert_eq!(previous_state.reverts.len(), 1);

        let mut test = present_state;

        test.prepend_state(previous_state);

        assert_eq!(test.len(), 2);
        // The receiver keeps its own reverts.
        assert_eq!(test.reverts, present_reverts);
        // Account1 is not overwritten.
        assert_eq!(test.account(&address1).unwrap().info, Some(account1_changed));
        // Account2 got inserted
        assert_eq!(test.account(&address2).unwrap().info, Some(account2));
    }

    #[test]
    fn test_getters() {
        let mut builder = BundleState::builder(0..=3);

        // Test get_states and get_states_mut
        assert!(builder.get_states().is_empty());
        builder.get_states_mut().insert(account1());
        assert!(builder.get_states().contains(&account1()));

        // Test get_state_original_mut
        assert!(builder.get_state_original_mut().is_empty());
        builder.get_state_original_mut().insert(account1(), AccountInfo::default());
        assert!(builder.get_state_original_mut().contains_key(&account1()));

        // Test get_state_present_mut
        assert!(builder.get_state_present_mut().is_empty());
        builder.get_state_present_mut().insert(account1(), AccountInfo::default());
        assert!(builder.get_state_present_mut().contains_key(&account1()));

        // Test get_state_storage_mut
        assert!(builder.get_state_storage_mut().is_empty());
        builder.get_state_storage_mut().insert(storage1(), HashMap::default());
        assert!(builder.get_state_storage_mut().contains_key(&storage1()));

        // Test get_reverts_mut
        assert!(builder.get_reverts_mut().is_empty());
        builder.get_reverts_mut().insert((0, account1()));
        assert!(builder.get_reverts_mut().contains(&(0, account1())));

        // Test get_revert_range_mut
        assert_eq!(builder.get_revert_range_mut().clone(), 0..=3);

        // Test get_revert_account_mut
        assert!(builder.get_revert_account_mut().is_empty());
        builder.get_revert_account_mut().insert((0, account1()), Some(None));
        assert!(builder.get_revert_account_mut().contains_key(&(0, account1())));

        // Test get_revert_storage_mut
        assert!(builder.get_revert_storage_mut().is_empty());
        builder.get_revert_storage_mut().insert((0, storage1()), vec![(slot1(), U256::ZERO)]);
        assert!(builder.get_revert_storage_mut().contains_key(&(0, storage1())));

        // Test get_contracts_mut
        assert!(builder.get_contracts_mut().is_empty());
        builder.get_contracts_mut().insert(B256::default(), Bytecode::default());
        assert!(builder.get_contracts_mut().contains_key(&B256::default()));
    }
}
