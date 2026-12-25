// SPDX-License-Identifier: Apache-2.0

use super::tx::*;

#[test]
fn a_command_and_its_descriptor_are_as_the_card_reads_them() {
    let mut bytes = [0xaa_u8; COMMAND];
    let mut descriptor = [0xaa_u8; DESCRIPTOR];
    let data = [7u8; 30];
    let command = Command {
        group: 1,
        command: 3,
        data: &data,
    };
    build(&mut bytes, &mut descriptor, 0x1_0000_2000, 0x105, command).unwrap();
    assert_eq!(bytes[..8], [3, 1, 5, 0, 30, 0, 0, 0]);
    assert_eq!(bytes[8..38], data);
    assert!(bytes[38..].iter().all(|&b| b == 0));
    assert_eq!(descriptor[..2], [2, 0]);
    assert_eq!(descriptor[2..4], [20, 0]);
    assert_eq!(descriptor[4..12], 0x1_0000_2000_u64.to_le_bytes());
    assert_eq!(descriptor[12..14], [18, 0]);
    assert_eq!(descriptor[14..22], 0x1_0000_2014_u64.to_le_bytes());
    assert!(descriptor[22..].iter().all(|&b| b == 0));
    // A short command is one piece.
    let short = Command {
        group: 1,
        command: 3,
        data: &[1, 2, 3, 4],
    };
    build(&mut bytes, &mut descriptor, 0x3000, 0, short).unwrap();
    assert_eq!(descriptor[..4], [1, 0, 12, 0]);
    assert!(descriptor[12..].iter().all(|&b| b == 0));
    let long = [0u8; COMMAND];
    let too = Command {
        group: 1,
        command: 3,
        data: &long,
    };
    assert!(build(&mut bytes, &mut descriptor, 0, 0, too).is_none());
}
