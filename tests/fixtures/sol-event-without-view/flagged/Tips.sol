// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

// Tips are paid and announced, never recorded.
contract Tips {
    address public owner;

    event Tipped(address indexed from, uint256 value, string note);

    constructor() {
        owner = msg.sender;
    }

    function tip(string calldata note) external payable {
        emit Tipped(msg.sender, msg.value, note);
    }

    receive() external payable {
        emit Tipped(msg.sender, msg.value, "");
    }
}
