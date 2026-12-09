// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

// An abstract base: the contract that inherits it decides what to store.
abstract contract Announcer {
    event Announced(address indexed by, string text);

    function announce(string calldata text) external virtual {
        emit Announced(msg.sender, text);
    }

    function _stored() internal view virtual returns (uint256);
}
