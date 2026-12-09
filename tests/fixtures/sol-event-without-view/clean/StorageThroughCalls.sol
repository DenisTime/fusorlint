// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import {StorageSlot} from "@openzeppelin/contracts/utils/StorageSlot.sol";
import {ERC1967Utils} from "@openzeppelin/contracts/proxy/ERC1967/ERC1967Utils.sol";
import {LibD} from "./LibD.sol";

// Storage written through a call result, or by a library called by name.

contract SlotProxy {
    bytes32 internal constant SLOT = 0x360894a13ba1a3210667c828492db98dca3e2076cc3735a920a3ca505d382bbc;

    event Upgraded(address indexed implementation);

    function upgrade(address newImplementation) external {
        StorageSlot.getAddressSlot(SLOT).value = newImplementation;
        emit Upgraded(newImplementation);
    }
}

contract Diamond {
    event OwnerChanged(address indexed o);

    function setOwner(address o) external {
        LibD.ds().owner = o;
        emit OwnerChanged(o);
    }
}

contract Namespaced {
    struct S {
        uint256 value;
    }

    event ValueChanged(uint256 v);

    function set(uint256 v) external {
        _s().value = v;
        emit ValueChanged(v);
    }

    function _s() internal pure returns (S storage s) {
        assembly {
            s.slot := 0x01
        }
    }
}

contract UupsLike {
    event Upgraded2(address indexed impl);

    function upgrade(address impl) external {
        ERC1967Utils.upgradeToAndCall(impl, "");
        emit Upgraded2(impl);
    }
}
