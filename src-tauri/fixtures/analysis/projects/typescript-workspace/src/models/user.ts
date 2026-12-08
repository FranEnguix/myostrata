/** Something with an identity. */
export interface Entity {
  id: string;
}

export enum Role {
  Admin,
  Member,
}

export class User implements Entity {
  constructor(public id: string, private role: Role) {}
}

export default User;
