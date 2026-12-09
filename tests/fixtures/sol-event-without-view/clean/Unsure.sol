// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

// Cases the heuristic cannot judge, so it stays silent.
contract Unsure {
    uint256 private _total;

    event Ping();
    event Raw(uint256 slot, uint256 value);
    event Total(uint256 value);
    event Quoted(uint256 value);

    // No data to lose.
    function ping() external {
        emit Ping();
    }

    // Assembly may write storage.
    function raw(uint256 slot, uint256 value) external {
        assembly {
            sstore(slot, value)
        }
        emit Raw(slot, value);
    }

    // The argument is read from storage.
    function total() external {
        emit Total(_total);
    }

    // The argument comes from a call whose result may be stored data.
    function quote(address pool) external {
        emit Quoted(IPool(pool).price());
    }
}

interface IPool {
    function price() external view returns (uint256);
}
