use std::array::TryFromSliceError;
use std::collections::HashMap;
use std::collections::BTreeMap;
use std::collections::VecDeque;
use std::fs;
use std::fmt;
use std::str::Utf8Error;
use clap::Parser;

#[derive(Parser, Debug)]
#[command(
    version, 
    about = "This is a command line tool for compressing and decompressing a plain text file", 
    long_about = None
)]
pub struct Config {
    #[arg(
        short,
        long,
        help = "Specify decode mode to decompress a previously compressed file",
    )]
    decode: bool,

    #[arg(
        short = 'f',
        long, 
        help = "Enter the path to the file which should be compressed/decompressed",
    )]
    input_file_path: String,

    #[arg(
        short,
        long, 
        help = "Enter the path to the compressed/decompressed output file",
    )]
    output_file_path: String,
} 

/*
Node is a recursive data type because each Node can hold up to two child Nodes inside itself.
The child nodes, left and right, must therefore be wrapped in a smart pointer Box type so that the size of
a Node can be known at compile time.
*/
#[derive(Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Node {
    byte: Option<u8>,
    score: u32,
    left: Option<Box<Node>>,
    right: Option<Box<Node>>,
}

impl Node {
    fn new(byte: Option<u8>, score: u32, left: Option<Box<Node>>, right: Option<Box<Node>>) -> Self {
        Self {
            byte,
            score,
            left,
            right,
        }
    }
}

pub enum GcompError {
    Io(std::io::Error),
    Utf8(Utf8Error),
    FileEmpty,
    TryFromSlice(TryFromSliceError)
}

impl From<std::io::Error> for GcompError {
    fn from(error: std::io::Error) -> Self {
        GcompError::Io(error)
    }
}

impl From<Utf8Error> for GcompError {
    fn from(error: Utf8Error) -> Self {
        GcompError::Utf8(error)
    }
}

impl From<TryFromSliceError> for GcompError {
    fn from(error: TryFromSliceError) -> Self {
        GcompError::TryFromSlice(error)
    }
}

impl fmt::Display for GcompError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            GcompError::Io(e) => write!(f, "Error: {e}"),
            GcompError::Utf8(e) => write!(f, "Error: {e}"),
            GcompError::FileEmpty => write!(f, "Error: File cannot be empty"),
            GcompError::TryFromSlice(e) => write!(f, "Error: {e}"),
        }
    }
}

pub fn run(config: Config) -> Result<(), GcompError> {
    if !config.decode {
        // Read the file content to a String.  Will throw an error if the file is empty.
        let text: String = fs::read_to_string(config.input_file_path)?;
        if text.is_empty() {
            return Err(GcompError::FileEmpty);
        }

        /*
        The compress function returns a Vec containing the bytes representing the encoded text.
        These bytes are then written to a file at output_file_path.
        */
        let text_as_bytes: &[u8] = text.as_bytes();
        let compressed_data: Vec<u8> = compress(text_as_bytes);
        fs::write(&config.output_file_path, compressed_data)?;
    } else {
        let compressed_data: Vec<u8> = fs::read(config.input_file_path)?;
        let decompressed_data: Vec<u8> = decompress(compressed_data)?;
        let text: &str = str::from_utf8(&decompressed_data[..])?;
        fs::write(&config.output_file_path, text)?;
    }

    Ok(())
}

// Compresses the bytes from the file.
fn compress(bytes: &[u8]) -> Vec<u8> {
    /*
    Ordering keys is necessary because freq_map needs to be rebuilt 
    from the header data in the compressed file when decoding takes place
    and must be ordered to produce the same Huffman tree. 
    */
    let freq_map: BTreeMap<u8, u32> = get_byte_frequencies(&bytes);
    
    let mut huffman_codes: HashMap<u8, Vec<u8>> = HashMap::new();

    // If a file only has one unique byte, the freq_map alone is enough to decode a file.
    if freq_map.len() != 1 {
        /*
        freq_map is later used again to build the header data of the compressed file, so
        must be passed as a reference.
        */
        let tree: Node = build_huffman_tree(&freq_map);
        let base: Box<Node> = Box::new(tree);
        let path: Vec<u8> = Vec::new();
        generate_huffman_codes(base, path, &mut huffman_codes);
    }

    generate_file_content(bytes, freq_map, huffman_codes)
}

// Calculates the frequency of each unique byte in the byte slice.
fn get_byte_frequencies(bytes: &[u8]) -> BTreeMap<u8, u32> {
    let mut freq_map: BTreeMap<u8, u32> = BTreeMap::new();
    for byte in bytes {
        freq_map.entry(*byte).and_modify(|freq: &mut u32| *freq += 1).or_insert(1);
    }
    freq_map
}

// Builds a Huffman tree using freq_map
fn build_huffman_tree(freq_map: &BTreeMap<u8, u32>) -> Node {
    let mut nodes: Vec<Node> = vec![];

    /*
    Dereference each key, value pair in freq map to create a new Node and push it to 
    the nodes vector.  All nodes will initially have no left/right child nodes.
    */
    for (k, v) in freq_map.iter() {
        nodes.push(Node::new(Some(*k), *v, None, None));
    }
    
    // Sort so that the nodes with the lowest score will be at the start of the vector.
    nodes.sort_by(|a: &Node, b: &Node| a.score.cmp(&b.score));
    
    /*
    Convert the vector into a VecDeque.  This makes it easy to pop nodes off the front
    of the queue.
    */
    let mut node_queue: VecDeque<Node> = nodes.into();
    
    /*
    Nodes at the front of the queue will be merged and re-inserted based on their combined
    score.  Eventually, this will result in only one Node being left in the queue.  This will
    be the base of the tree.
    */
    while node_queue.len() > 1 {
        /*
        The queue must be at least two nodes long for the loop to execute, so it's safe to use
        unwrap twice in a row here.
        */
        let left_child: Node = node_queue.pop_front().unwrap();
        let right_child: Node = node_queue.pop_front().unwrap();

        // A merged node is created by adding the scores of the left and right nodes.
        let merged_node: Node = Node::new(
            None, 
            left_child.score + right_child.score,
            Some(Box::new(left_child)),
            Some(Box::new(right_child)),
        );
        
        /*
        Iterate over the remaining nodes in the queue.  Find the first node which
        has a higher score than merged_node.  The position of this node is where
        we will insert the merged_node.
        */
        let mut pos: usize = node_queue.len();
        for (i, node) in node_queue.iter().enumerate() {
            if node.score > merged_node.score {
                pos = i;
                break;
            }
        }
        node_queue.insert(pos, merged_node);
    }

    /*
    Once the loop ends, that means node_queue only has one node.
    It will have at least one because a merged node is inserted on every
    iteration of the loop, hence it's safe to use pop_front/unwrap to
    return the node.
    */
    node_queue.pop_front().unwrap()
}

// This is a recursive function for generating Huffman codes for each unique byte.
fn generate_huffman_codes(base: Box<Node>, path: Vec<u8>, huffman_codes: &mut HashMap<u8, Vec<u8>>) {
    let left_node: Box<Node> = base.left.unwrap();
    let right_node: Box<Node> = base.right.unwrap();

    let mut left_path: Vec<u8> = path.clone();
    left_path.push(0);

    let mut right_path: Vec<u8> = path.clone();
    right_path.push(1);

    if let Some(x) = left_node.byte {
        huffman_codes.insert(x, left_path);
    } else {
        generate_huffman_codes(left_node, left_path, huffman_codes);
    }

    if let Some(x) = right_node.byte {
        huffman_codes.insert(x, right_path);
    } else {
        generate_huffman_codes(right_node, right_path, huffman_codes);
    }
}

// Generate the content that will go in the compressed files including a header as well as the data itself.
fn generate_file_content(bytes: &[u8], freq_map: BTreeMap<u8, u32>, huffman_codes: HashMap<u8, Vec<u8>>) -> Vec<u8> {
    let mut file_content: Vec<u8> = Vec::new();

    let bytes_len: usize = bytes.len();
    append_header(&mut file_content, bytes_len, freq_map);

    // Only add the encoded bits if huffman_codes is populated.
    if huffman_codes.len() > 0 {
        append_encoded_payload(&mut file_content, bytes, huffman_codes);
    }

    file_content
}

fn append_header(file_content: &mut Vec<u8>, bytes_len: usize, freq_map: BTreeMap<u8, u32>) {
    // It's safe to use unwrap here as it's already been checked that the file had at least one byte.
    let num_unique_bytes: u32 = freq_map.keys().len().try_into().unwrap();
    let total_bytes: u32 = bytes_len.try_into().unwrap();

    // Add num_unique_bytes to file_content as big-endian bytes.
    for byte in num_unique_bytes.to_be_bytes() {
        file_content.push(byte);
    }

    // Add total bytes to the file_content as big-endian bytes.
    for byte in total_bytes.to_be_bytes() {
        file_content.push(byte);
    }

    // Add each key from the freq map to file_content followed by it's frequency value as big-endian bytes.
    for (k, v) in freq_map {
        file_content.push(k);

        for byte in v.to_be_bytes() {
            file_content.push(byte);
        }
    }
}

fn append_encoded_payload(file_content: &mut Vec<u8>, bytes: &[u8], huffman_codes: HashMap<u8, Vec<u8>>) {
    let mut current_byte: u8 = 0;
    let mut bits_in_current_byte: u8 = 0;

    // For each byte in the original text, add the huffman encoding to file_content
    for byte in bytes {
        // It's safe to use unwrap as all unique bytes from the text are keys in huffman_codes
        let huffman_code: &Vec<u8> = huffman_codes.get(&byte).unwrap();

        // Add each bit one-by-one
        for bit in huffman_code {
            // left bit shift by one and do a bitwise-or with either 00000000 or 00000001
            current_byte = (current_byte << 1) | bit;
            bits_in_current_byte += 1;

            // Once eight bits are added, push the byte to file_content and reset.
            if bits_in_current_byte == 8 {
                file_content.push(current_byte);
                current_byte = 0;
                bits_in_current_byte = 0;
            }
        }
    }

    // If the last byte is not complete, add 0's to the end.
    if bits_in_current_byte > 0 {
        current_byte <<= 8 - bits_in_current_byte;
        file_content.push(current_byte);
    }
}

// Decompress the file.
fn decompress(compressed_data: Vec<u8>) -> Result<Vec<u8>, GcompError> {
    let mut offset: usize = 0;
    let (unique_byte_count, total_byte_count) =
        read_fixed_header(&compressed_data, &mut offset)?;

    let freq_map: BTreeMap<u8, u32> = 
        read_freq_map(&compressed_data, unique_byte_count, &mut offset)?;
    
    let decoded_bytes: Vec<u8> = decode_data(freq_map, total_byte_count, compressed_data, &mut offset);
    
    Ok(decoded_bytes)
}

// Get the unique byte count and total byte count from the file header.
fn read_fixed_header(compressed_data: &Vec<u8>, offset: &mut usize) -> Result<(u32, u32), GcompError> {
    // Read the unique byte count from the header.
    let unique_byte_count_bytes: [u8; 4] = <[u8; 4]>::try_from(&compressed_data[*offset..*offset+4])?;
    let unique_byte_count: u32 = u32::from_be_bytes(unique_byte_count_bytes);
    *offset += 4;

    // Read the total byte count from the header.
    let total_byte_count_bytes: [u8; 4] = <[u8; 4]>::try_from(&compressed_data[*offset..*offset+4])?;
    let total_byte_count: u32 = u32::from_be_bytes(total_byte_count_bytes);
    *offset += 4;

    Ok((unique_byte_count, total_byte_count))
}

// Read freq_map from the file header.
fn read_freq_map(compressed_data: &Vec<u8>, unique_byte_count: u32, offset: &mut usize) -> Result<BTreeMap<u8, u32>, GcompError> {
    let mut freq_map: BTreeMap<u8, u32> = BTreeMap::new();
    let mut i: u32 = 0;
    while i < unique_byte_count {
        let unique_byte: u8 = compressed_data[*offset];
        *offset += 1;
        let freq_bytes: [u8; 4] = <[u8; 4]>::try_from(&compressed_data[*offset..*offset+4])?;
        *offset += 4;
        let freq: u32 = u32::from_be_bytes(freq_bytes);
        freq_map.insert(unique_byte, freq);
        i += 1;
    }

    Ok(freq_map)
}

fn decode_data(freq_map: BTreeMap<u8, u32>, total_byte_count: u32, compressed_data: Vec<u8>, offset: &mut usize) -> Vec<u8> {
    /*
    If there is only one unique byte, add that byte to decoded_bytes freq times.
    Else, re-build the Huffman tree to decode the compressed data.
    */
    let mut decoded_bytes: Vec<u8> = Vec::new();
    if freq_map.len() == 1 {
        let (&byte, &freq) = freq_map.first_key_value().unwrap();
        decoded_bytes.resize(freq as usize, byte);
    } else {
        let tree: Node = build_huffman_tree(&freq_map);

        // Traverse the tree to decode the compressed bytes.
        let mut current_node: &Node = &tree;
        let mut decoded_byte_count: u32 = 0;
        while decoded_byte_count < total_byte_count {
            let reading_frame: &u8 = &compressed_data[*offset];
            // Iterate over 7, 6, 5, 4, 3, 2, 1, 0
            for shift_amt in (0..8).rev() {
                // Right shift and do a bitwise and to determine if each bit is a one or zero
                let bit: u8 = (reading_frame >> shift_amt) & 1;

                /*
                Use the calculated bit to follow the left or right path down the tree.
                It's safe to use unwrap here because if we get to a leaf node,
                current_node is reset to the top node of the tree.
                */
                if bit == 0 {
                    current_node = &current_node.left.as_ref().unwrap();
                } else {
                    current_node = &current_node.right.as_ref().unwrap();
                }

                // Check if current node is a leaf node.  If so, push it's byte value to decoded_bytes.
                if let Some(byte) = current_node.byte {
                    decoded_bytes.push(byte);
                    current_node = &tree;
                    decoded_byte_count += 1;
                    
                    /*
                    This is to break out of the for loop as there could be zeroes padded at the
                    end of the last compressed byte which we don't want to read.
                    */
                    if decoded_byte_count == total_byte_count {
                        break;
                    }
                }
            }

            // Increment the offset to read the next compressed byte.
            *offset += 1;
        }
    }

    decoded_bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example_freq_map() -> BTreeMap<u8, u32> {
        BTreeMap::from([
            (b'A', 4),
            (b'G', 3),
            (b'C', 2),
            (b'T', 1),
        ])
    }

    fn example_tree() -> Node {
        Node {
            byte: None,
            score: 10,
            left: Some(
                Box::new(
                    Node {
                        byte: Some(b'A'),
                        score: 4,
                        left: None,
                        right: None,
                    },
                )
            ),
            right: Some(
                Box::new(
                    Node {
                        byte: None,
                        score: 6,
                        left: Some(
                            Box::new(
                                Node {
                                    byte: Some(b'G'),
                                    score: 3,
                                    left: None,
                                    right: None,
                                },
                            )
                        ),
                        right: Some(
                            Box::new(
                                Node {
                                    byte: None,
                                    score: 3,
                                    left: Some(
                                        Box::new(
                                            Node {
                                                byte: Some(b'T'),
                                                score: 1,
                                                left: None,
                                                right: None,
                                            },
                                        )
                                    ),
                                    right: Some(
                                        Box::new(
                                            Node {
                                                byte: Some(b'C'),
                                                score: 2,
                                                left: None,
                                                right: None,
                                            },
                                        )
                                    ),
                                },
                            )
                        ),
                    },
                )
            ),
        }
    }

    #[test]
    fn test_get_frequencies() {
        let text_as_bytes = "AGATACGCAG".as_bytes();
        let expected = example_freq_map();
        let freq_map = get_byte_frequencies(text_as_bytes);
        assert_eq!(expected, freq_map);
    }

    #[test]
    fn test_build_huffman_tree() {
        let freq_map = example_freq_map();
        let expected = example_tree();
        let huffman_tree = build_huffman_tree(&freq_map);
        assert_eq!(expected, huffman_tree);
    }

    #[test]
    fn test_generate_huffman_codes() {
        let tree = example_tree();
        let expected = HashMap::from([
            (b'A', vec![0]),
            (b'G', vec![1, 0]),
            (b'T', vec![1, 1, 0]),
            (b'C', vec![1, 1, 1]),
        ]);
        let mut huffman_codes: HashMap<u8, Vec<u8>> = HashMap::new();
        generate_huffman_codes(Box::new(tree), vec![], &mut huffman_codes);
        assert_eq!(expected, huffman_codes);
    }
}