// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

contract Helpers {
    address constant MULTICALL3 = 0xcA11bde05977b3631167028862bE2a173976CA11;
    address constant PERMIT2 = 0x000000000022d473030f116ddee9f6b43ac78ba3;
    address constant CREATE2_PROXY = 0x4E59B44847B379578588920CA78FBF26C0B4956C;
    address public entryPointV06 = 0x5FF137D4b0FDCD49DcA30c7CF57E578a026d2789;

    function entryPointV07() external pure returns (address) {
        return 0x0000000071727De22E5E9d8BAf0edAc6f37da032;
    }
}
