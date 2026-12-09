// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

// The event's arguments are read from a struct kept in a mapping.
contract Orders {
    struct Order {
        address maker;
        uint256 amount;
        bool filled;
    }

    mapping(uint256 => Order) private _orders;

    event Filled(address indexed maker, uint256 amount);
    event Cancelled(address indexed maker, uint256 amount);

    function fill(uint256 id) external {
        Order storage order = _orders[id];
        order.filled = true;
        emit Filled(order.maker, order.amount);
    }

    function cancel(uint256 id) external {
        Order memory order = _orders[id];
        require(order.maker == msg.sender, "not maker");
        emit Cancelled(order.maker, order.amount);
    }
}
