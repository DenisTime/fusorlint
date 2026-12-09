// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

// Only an interface: it declares the event, it emits nothing.
interface IVault {
    event Deposited(address indexed from, uint256 amount);

    function deposit(uint256 amount) external;
}
