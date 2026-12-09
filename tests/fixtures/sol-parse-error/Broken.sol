// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

// Kontratë e shkruar përgjysmë: mungon pikëpresja më poshtë.
contract Broken {
    address constant HELPER = 0xcA11bde05977b3631167028862bE2a173976CA11;
    event Deposited(address from, uint256 amount);

    function deposit(uint256 amount) external {
        uint256 x = amount
        emit Deposited(msg.sender, x);
    }
}
