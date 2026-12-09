// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

// A public mapping named after the event's subject: `deposits` for `Deposited`.
// The function that emits stores nothing, but the mapping can be read.
contract Escrow {
    address public immutable keeper;
    mapping(address => uint256) public deposits;

    event Deposited(address indexed from, uint256 amount);

    constructor() {
        keeper = msg.sender;
    }

    function deposit() external payable {
        emit Deposited(msg.sender, msg.value);
    }

    function record(address from, uint256 amount) external {
        require(msg.sender == keeper, "not keeper");
        deposits[from] += amount;
    }
}
