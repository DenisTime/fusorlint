// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

interface IMulticall3 {
    struct Call3 {
        address target;
        bool allowFailure;
        bytes callData;
    }

    struct Result {
        bool success;
        bytes returnData;
    }

    function aggregate3(Call3[] calldata calls) external payable returns (Result[] memory);
}

/// Reads the owners of several names in one call.
contract Batcher {
    // Multicall3 sits at 0xcA11bde05977b3631167028862bE2a173976CA11 on many chains.
    IMulticall3 public constant MULTICALL3 = IMulticall3(0xcA11bde05977b3631167028862bE2a173976CA11);

    address public immutable registry;

    constructor(address registry_) {
        registry = registry_;
    }

    function owners(bytes32[] calldata names) external returns (IMulticall3.Result[] memory) {
        IMulticall3.Call3[] memory calls = new IMulticall3.Call3[](names.length);
        for (uint256 i = 0; i < names.length; i++) {
            calls[i] = IMulticall3.Call3({
                target: registry,
                allowFailure: true,
                callData: abi.encodeWithSignature("ownerOf(bytes32)", names[i])
            });
        }
        return MULTICALL3.aggregate3(calls);
    }
}
