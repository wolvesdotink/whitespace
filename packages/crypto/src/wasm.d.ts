/** Metro gives the address of the file in the web build, with its hash in the name. */
declare module "*.wasm" {
  const address: string;
  export default address;
}
