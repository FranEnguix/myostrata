use std::collections::HashMap;

use crate::model::{Role, User};

pub(crate) struct Cache {
    hits: HashMap<u32, User>,
    roles: Vec<Role>,
}
