fn clamp(value: i64, min: i64, max: i64) -> i64 {
    assert!(min <= max, "min ({min}) must be <= max ({max})");

    let ret: i64 = if value < min {
        min
    } else if value > max {
        max
    } else {
        value
    };

    ret
}

fn main() {
    let mut result = clamp(50, 0, 10);
    println!("clamp(50, 0, 10) = {result}");

    result = clamp(1, 34, 23);
    println!("clamp(1, 34, 23) = {result}");
}
