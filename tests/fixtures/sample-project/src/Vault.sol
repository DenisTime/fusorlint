// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

/// Holds deposits of the native currency, each readable by its owner.
contract Vault {
    mapping(address => uint256) public balanceOf;

    event Deposited(address indexed owner, uint256 balance);
    event Withdrawn(address indexed owner, uint256 balance);

    error Insufficient(uint256 balance);

    function deposit() external payable {
        balanceOf[msg.sender] += msg.value;
        emit Deposited(msg.sender, balanceOf[msg.sender]);
    }

    function withdraw(uint256 amount) external {
        uint256 balance = balanceOf[msg.sender];
        if (balance < amount) revert Insufficient(balance);
        balanceOf[msg.sender] = balance - amount;
        emit Withdrawn(msg.sender, balanceOf[msg.sender]);
        (bool sent, ) = msg.sender.call{value: amount}("");
        require(sent, "transfer failed");
    }
}
