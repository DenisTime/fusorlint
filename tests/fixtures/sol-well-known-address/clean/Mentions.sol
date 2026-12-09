// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

// Multicall3 lives at 0xcA11bde05977b3631167028862bE2a173976CA11 on many chains.
/* Permit2: 0x000000000022D473030F116dDEE9F6B43aC78BA3 */
contract Mentions {
    /// The proxy at 0x4e59b44847b379578588920cA78FbF26c0B4956C is not used here.
    string public note = "0x5FF137D4b0FDCD49DcA30c7CF57E578a026d2789";
    bytes public raw = hex"0000000071727De22E5E9d8BAf0edAc6f37da032";
    address public owner = 0x1111111111111111111111111111111111111111;
    uint256 public mask = 0xcA11bde05977b3631167028862bE2a173976CA1100;
}
