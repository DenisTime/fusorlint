// No viem or ethers import: the names alone say nothing.
const transport = webSocket(process.env.WSS_URL);
const provider = new WebSocketProvider(process.env.WSS_URL);
export { transport, provider };
