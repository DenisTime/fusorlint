// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import {Batcher} from "../src/Batcher.sol";
import {Registry} from "../src/Registry.sol";

interface Vm {
    function etch(address target, bytes calldata code) external;
    function getDeployedCode(string calldata artifact) external returns (bytes memory);
}

contract BatcherTest {
    Vm internal constant vm = Vm(address(uint160(uint256(keccak256("hevm cheat code")))));

    function setUp() public {
        // A local test chain has no Multicall3: put its code at its usual address.
        vm.etch(0xcA11bde05977b3631167028862bE2a173976CA11, vm.getDeployedCode("Multicall3.sol"));
    }

    function test_owners() public {
        Registry registry = new Registry();
        registry.register("alice");
        Batcher batcher = new Batcher(address(registry));
        bytes32[] memory names = new bytes32[](1);
        names[0] = "alice";
        require(batcher.owners(names).length == 1, "one result");
    }
}
