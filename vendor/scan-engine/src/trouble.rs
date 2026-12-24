//! Everything that can go wrong, in plain words.

use std::fmt;

/// What went wrong. `Display` gives one plain sentence; [`Trouble::advice`] says what to do about it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Trouble {
    /// The person stopped it. Nothing to show.
    Cancelled,
    /// Nothing answers at this address, or the scanner is switched off.
    OutOfReach,
    /// The scanner is there but did not wake up in time.
    Asleep,
    /// Somebody else is using it, or it is still at work on something.
    Busy,
    FeederEmpty,
    PaperJam,
    /// The lid or a door is open.
    LidOpen,
    /// The feeder pulled in two sheets at once.
    TwoSheets,
    /// The scanner says that it is out of order.
    OutOfOrder,
    /// The scanner wants a password.
    Password,
    /// The scanner does not offer what was asked for.
    NotOffered(String),
    /// The scanner said no. Its own words or number are inside.
    Refused(String),
    /// The scanner's answer made no sense.
    Strange(String),
    /// The connection broke in the middle.
    Dropped,
    /// This many pages went through the feeder but did not arrive.
    Missing(u32),
    /// Something answers at this address, but it is not a scanner.
    NotAScanner,
    /// The computer does not let the program use the network, or the scanner.
    NotAllowed,
    /// The cable part of the system gave this error.
    Cable(String),
    /// This computer has nothing to read text with. What is missing is inside.
    CannotRead(String),
    /// The file is not a picture that can be read.
    NotAPicture(String),
}

impl fmt::Display for Trouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use Trouble::*;
        f.write_str(match self {
            Cancelled => "Stopped.",
            OutOfReach => "The scanner does not answer.",
            Asleep => "The scanner is not waking up.",
            Busy => "The scanner is busy.",
            FeederEmpty => "There is no paper in the feeder.",
            PaperJam => "Paper is stuck in the scanner.",
            LidOpen => "The scanner's lid or door is open.",
            TwoSheets => "Two sheets went through at once.",
            OutOfOrder => "The scanner says it is out of order.",
            Password => "The scanner asks for a password.",
            NotOffered(what) => return write!(f, "This scanner cannot do that: {what}."),
            Refused(why) if why.is_empty() => "The scanner said no.",
            Refused(why) => return write!(f, "The scanner said no ({why})."),
            Strange(_) => "The scanner gave an answer that makes no sense.",
            Dropped => "The connection to the scanner broke off.",
            Missing(1) => "One page did not arrive.",
            Missing(n) => return write!(f, "{n} pages did not arrive."),
            NotAScanner => "Something answers at that address, but it is not a scanner.",
            NotAllowed => "This computer does not let the program reach the scanner.",
            Cable(why) if why.is_empty() => "The scanner on the cable is not working.",
            Cable(why) => return write!(f, "The scanner on the cable is not working ({why})."),
            CannotRead(why) => return write!(f, "This computer cannot read the text: {why}."),
            NotAPicture(why) if why.is_empty() => "This is not a picture that can be opened.",
            NotAPicture(why) => return write!(f, "This picture cannot be opened ({why})."),
        })
    }
}
impl std::error::Error for Trouble {}

impl Trouble {
    /// What the person can do, in one or two short sentences.
    pub fn advice(&self) -> &'static str {
        use Trouble::*;
        match self {
            Cancelled => "",
            OutOfReach => "Check that it is switched on and on the same network as this computer, then try again.",
            Asleep => "Press any button on the scanner, wait until its lights are steady, then try again.",
            Busy => "Wait until it has finished, then try again.",
            FeederEmpty => "Put the pages in the feeder, or lay one page on the glass, then try again.",
            PaperJam => "Open the scanner, take the paper out, close it, then try again. The pages already scanned are safe.",
            LidOpen => "Close it, then try again.",
            TwoSheets => "Put the last sheets back in the feeder, then carry on. The pages already scanned are safe.",
            OutOfOrder => "Look at the message on the scanner. Switching it off and on again often helps.",
            Password => "Turn off the password for scanning in the scanner's own settings page.",
            NotOffered(_) => "Choose something else under Options.",
            Refused(_) | Strange(_) => "Try again. If it keeps happening, switch the scanner off and on.",
            Dropped => "Try again. If it keeps happening, move the scanner closer to the Wi-Fi.",
            Missing(_) => "Compare the pages here with your stack, and scan what is missing once more.",
            NotAScanner => "Check the address. The scanner usually shows it in its network settings.",
            NotAllowed => {
                if cfg!(target_os = "macos") {
                    "Open System Settings, Privacy & Security, Local Network, and switch it on for this program."
                } else {
                    "Allow this program in the firewall, then try again."
                }
            }
            Cable(_) => "Unplug the cable, plug it in again, then try once more.",
            CannotRead(_) => "Pages can still be scanned and saved. They will not be searchable.",
            NotAPicture(_) => "Use a photo or a picture, such as a JPEG or PNG file.",
        }
    }
    /// The details for a bug report, not for the person.
    pub fn details(&self) -> String {
        format!("{self:?}")
    }
    /// Trying again by itself may help.
    pub fn may_pass(&self) -> bool {
        matches!(self, Trouble::Busy | Trouble::Asleep | Trouble::Dropped | Trouble::OutOfReach)
    }
}
