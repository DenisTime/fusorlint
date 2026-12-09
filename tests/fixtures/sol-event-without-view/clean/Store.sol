// SPDX-License-Identifier: MIT OR Apache-2.0
pragma solidity ^0.8.24;

contract Store {
    uint256 public value;
    event Stored(address indexed by, uint256 value);

    function store(uint256 newValue) external {
        value = newValue;
        emit Stored(msg.sender, newValue);
    }
}
