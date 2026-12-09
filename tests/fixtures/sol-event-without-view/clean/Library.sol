// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

// Only a library: it has no storage of its own to keep the data in.
library Audit {
    event Checked(address indexed who, uint256 amount);

    function check(address who, uint256 amount) public {
        emit Checked(who, amount);
    }
}
