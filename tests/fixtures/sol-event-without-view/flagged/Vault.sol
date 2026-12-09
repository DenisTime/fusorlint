// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

interface IERC20 {
    function transferFrom(address from, address to, uint256 amount) external returns (bool);
}

// Takes deposits and keeps no record of who deposited what: the event is the
// only trace. It writes storage, but nothing the event carries.
contract Vault {
    IERC20 public immutable token;
    uint256 public lastBlock;

    event Deposited(address indexed from, uint256 amount);

    constructor(IERC20 token_) {
        token = token_;
    }

    function deposit(uint256 amount) external {
        require(amount > 0, "zero");
        token.transferFrom(msg.sender, address(this), amount);
        lastBlock = block.number;
        emit Deposited(msg.sender, amount);
    }
}
