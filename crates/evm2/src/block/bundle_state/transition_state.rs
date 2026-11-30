use super::{BundleStorage, TransitionAccount};
use alloy_primitives::{
    Address,
    map::{AddressMap, HashMap},
};

/// State of accounts in transition between transaction executions.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct TransitionState {
    /// Block state account with account state
    pub transitions: AddressMap<TransitionAccount>,
    /// Storage words the block changed, each with its value before and after the block.
    pub storage: BundleStorage,
}

impl TransitionState {
    /// Create new transition state containing one [`TransitionAccount`].
    pub fn single(address: Address, transition: TransitionAccount) -> Self {
        let mut transitions = HashMap::default();
        transitions.insert(address, transition);
        TransitionState { transitions, storage: BundleStorage::default() }
    }

    /// Take the contents of this [`TransitionState`] and replace it with an
    /// empty one.
    ///
    /// See [core::mem::take].
    pub fn take(&mut self) -> TransitionState {
        core::mem::take(self)
    }

    /// Clear the transition state.
    pub fn clear(&mut self) {
        self.transitions.clear();
        self.storage.clear();
    }
}
