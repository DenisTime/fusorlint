// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

// The public function writes storage, then calls an internal function that
// emits. The emitter alone stores nothing; its caller did.
contract Ledger {
    mapping(address => uint256) private _credit;

    event Credited(address indexed to, uint256 amount);

    function credit(uint256 amount) external {
        _credit[msg.sender] += amount;
        _announce(msg.sender, amount);
    }

    function balanceOf(address who) external view returns (uint256) {
        return _credit[who];
    }

    function _announce(address to, uint256 amount) private {
        emit Credited(to, amount);
    }
}
