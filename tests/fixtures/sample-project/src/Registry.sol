// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

/// Names, each registered by its owner, who may attach notes to it.
contract Registry {
    mapping(bytes32 => address) public ownerOf;

    event Registered(bytes32 indexed name, address indexed owner);
    event Noted(bytes32 indexed name, string note);

    error Taken(bytes32 name);
    error NotOwner(bytes32 name);

    function register(bytes32 name) external {
        if (ownerOf[name] != address(0)) revert Taken(name);
        ownerOf[name] = msg.sender;
        emit Registered(name, msg.sender);
    }

    function note(bytes32 name, string calldata text) external {
        if (ownerOf[name] != msg.sender) revert NotOwner(name);
        emit Noted(name, text);
    }
}
