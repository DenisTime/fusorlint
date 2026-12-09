// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

// Kontratë e plotë: shkruhet dhe lexohet.
contract Fine {
    uint256 public total;

    function add(uint256 amount) external {
        total += amount;
    }
}
