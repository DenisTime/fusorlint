// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import {ERC20} from "@openzeppelin/contracts/token/ERC20/ERC20.sol";
import {EnumerableSet} from "@openzeppelin/contracts/utils/structs/EnumerableSet.sol";

// The arguments go to functions that may store them: an inherited `_mint`
// this file cannot see, and a library attached to a set.
contract Points is ERC20 {
    using EnumerableSet for EnumerableSet.AddressSet;

    EnumerableSet.AddressSet private _holders;

    event Minted(address indexed to, uint256 amount);
    event Joined(address indexed who);

    constructor() ERC20("Points", "PTS") {}

    function mint(address to, uint256 amount) external {
        _mint(to, amount);
        emit Minted(to, amount);
    }

    function join(address who) external {
        _holders.add(who);
        emit Joined(who);
    }
}
