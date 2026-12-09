// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

// The struct is copied to memory, changed and written back.
contract Book {
    struct O {
        uint256 a;
        address owner;
    }

    mapping(uint256 => O) private orders;

    event Resized(uint256 a);

    function resize(uint256 id, uint256 a) external {
        O memory o = orders[id];
        o.a = a;
        orders[id] = o;
        emit Resized(a);
    }
}
